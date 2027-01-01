//! Type 42 fonts: a TrueType font in the `sfnts` strings, glyphs found through CharStrings
//! (glyph name → glyph index), drawn in em units (Adobe Technical Note 5012).
//!
//! Upstream `craft-ps` runs the TrueType instructions of the fonts that need them through the
//! vendored `craft-font-instructions` and `craft-skrifa` crates. Those crates are not on
//! crates.io, so this port draws the stored points with `skrifa` and warns, once per
//! conversion, when [`skrifa::outline::OutlineGlyphCollection::require_interpreter`] reports a
//! hint-reliant font whose instructions are not run.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::TableProvider;
use skrifa::{GlyphId, MetadataProvider};

use crate::read::gstate::Seg;
use crate::read::interp::Interp;
use crate::read::obj::{name, Key, Obj, PArr, PDict, PStr, Storage};
use crate::read::type1::Glyph;

/// The array of a Type 42 font's TrueType data and the strings in it. Each one is a step of work.
fn sfnts(ip: &mut Interp, font: &PDict) -> Option<(PArr, Vec<PStr>)> {
    let Some(Obj::Array(array, _)) = font.get_name(b"sfnts") else {
        return None;
    };
    ip.charge(array.len as u64).ok()?;
    let strings = array
        .items()
        .into_iter()
        .map(|s| {
            if let Obj::Str(s, _) = s {
                Some(s)
            } else {
                None
            }
        })
        .collect::<Option<_>>()?;
    Some((array, strings))
}

/// Give `read` the font data that each string holds, up to the first false. An odd string's last byte is padding.
fn each_part(strings: &[PStr], mut read: impl FnMut(&[u8]) -> bool) -> bool {
    strings.iter().all(|s| {
        let bytes = s.buf.borrow();
        let part = s
            .off
            .checked_add(s.len & !1)
            .and_then(|end| bytes.get(s.off..end));
        read(part.unwrap_or_default())
    })
}

/// The strings joined.
fn joined(strings: &[PStr]) -> Vec<u8> {
    let mut out = Vec::new();
    each_part(strings, |part| {
        out.extend_from_slice(part);
        true
    });
    out
}

/// Whether `data` is the strings joined.
fn is_joined(data: &[u8], strings: &[PStr]) -> bool {
    let mut rest = data;
    each_part(strings, |part| {
        rest.strip_prefix(part).is_some_and(|after| {
            rest = after;
            true
        })
    }) && rest.is_empty()
}

struct Pen {
    path: Vec<Seg>,
    scale: f64,
    cur: (f64, f64),
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = (f64::from(x) * self.scale, f64::from(y) * self.scale);
        self.path.push(Seg::Move(p.0, p.1));
        self.cur = p;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = (f64::from(x) * self.scale, f64::from(y) * self.scale);
        self.path.push(Seg::Line(p.0, p.1));
        self.cur = p;
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        // A quadratic as the cubic with the same shape.
        let (c, p) = (
            (f64::from(cx) * self.scale, f64::from(cy) * self.scale),
            (f64::from(x) * self.scale, f64::from(y) * self.scale),
        );
        let a = (
            self.cur.0 + 2.0 / 3.0 * (c.0 - self.cur.0),
            self.cur.1 + 2.0 / 3.0 * (c.1 - self.cur.1),
        );
        let b = (p.0 + 2.0 / 3.0 * (c.0 - p.0), p.1 + 2.0 / 3.0 * (c.1 - p.1));
        self.path.push(Seg::Curve(a.0, a.1, b.0, b.1, p.0, p.1));
        self.cur = p;
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let s = self.scale;
        let p = (f64::from(x) * s, f64::from(y) * s);
        self.path.push(Seg::Curve(
            f64::from(x1) * s,
            f64::from(y1) * s,
            f64::from(x2) * s,
            f64::from(y2) * s,
            p.0,
            p.1,
        ));
        self.cur = p;
    }
    fn close(&mut self) {
        self.path.push(Seg::Close);
    }
}

/// The glyph index for a glyph name (CharStrings maps names to indices).
pub fn glyph_index(font: &PDict, glyph: &[u8]) -> u32 {
    let Some(Obj::Dict(cs)) = font.get_name(b"CharStrings") else {
        return 0;
    };
    cs.get(&Key::Name(name(glyph)))
        .and_then(|o| o.num())
        .and_then(|v| u32::try_from(v as i64).ok())
        .unwrap_or(0)
}

/// A Type 42 font's TrueType data.
pub struct Face {
    data: Vec<u8>,
    /// The `sfnts` array the data was read from, which the file can change afterwards.
    array: PArr,
    /// The font's outline collection says its glyphs need their TrueType instructions
    /// (`require_interpreter`), which this port does not run.
    hint_reliant: bool,
    /// The glyphs drawn from this font, so another size of it draws and charges them once.
    glyphs: RefCell<HashMap<GlyphId, Rc<Glyph>>>,
}

/// The TrueType data one conversion has read.
pub struct Faces {
    /// The fonts read, each once, by the length of their data. The memory limit bounds them.
    read: HashMap<usize, Vec<Rc<Face>>>,
    /// The Type 42 fonts among them by FID.
    by_fid: HashMap<usize, Rc<Face>>,
    /// The length of the data last read from an `sfnts` array, by the address of its storage and its start and length in
    /// it. The font read from it keeps the storage.
    by_array: HashMap<(usize, usize, usize), usize>,
    /// The font that each `sfnts` array was last found to hold, by the same key.
    found: HashMap<(usize, usize, usize), Found>,
}

impl Faces {
    /// The fonts of one conversion, with nothing read yet.
    pub fn new() -> Self {
        Self {
            read: HashMap::new(),
            by_fid: HashMap::new(),
            by_array: HashMap::new(),
            found: HashMap::new(),
        }
    }

    /// Remember that `array` holds the data of `face` until it or one of its strings is written.
    fn remember(&mut self, array: &PArr, writes: (u64, u64), face: &Rc<Face>) {
        let key = array_key(array);
        // An array that is forgotten here is compared once more when it is used again.
        if self.found.len() >= MAX_FOUND && !self.found.contains_key(&key) {
            self.found.clear();
        }
        self.found.insert(
            key,
            Found {
                _array: Rc::downgrade(&array.buf),
                writes,
                face: Rc::downgrade(face),
            },
        );
    }
}

/// The font an `sfnts` array held when its strings were last read.
struct Found {
    /// Keeps the address of the storage from another array, but not the strings in it.
    _array: Weak<Storage<Obj>>,
    writes: (u64, u64),
    face: Weak<Face>,
}

/// An `sfnts` array by the address of its storage and its start and length in it.
fn array_key(array: &PArr) -> (usize, usize, usize) {
    (Rc::as_ptr(&array.buf).addr(), array.off, array.len)
}

/// How often the array and its strings were written. While neither number changes, the array holds the same data: the
/// first one covers which strings are in it, and the count of a string only grows.
fn writes(array: &PArr, strings: &[PStr]) -> (u64, u64) {
    (
        array.buf.writes(),
        strings
            .iter()
            .fold(0, |sum, s| s.buf.writes().wrapping_add(sum)),
    )
}

/// Memory a kept font takes besides its data.
const KEPT_FACE_BYTES: usize = 256;
/// Memory a kept FID takes. A file can make any number of sizes of one font, each with its own.
pub(crate) const KEPT_FID_BYTES: usize = 64;
/// How many `sfnts` arrays are remembered with the font they hold. They don't count against the memory limit.
const MAX_FOUND: usize = 1024;
/// Memory a kept glyph takes besides its path.
const KEPT_GLYPH_BYTES: usize = 128;
/// Bytes of font data joined or compared per step of work, rounded up. Both are plain copies of memory, and a CIDFont
/// of many megabytes takes them each time the file has written to it.
const DATA_BYTES_PER_STEP: usize = 4096;

fn warn_once(ip: &mut Interp, warning: &str) {
    if !ip.warnings.iter().any(|w| w == warning) {
        ip.warnings.push(warning.into());
    }
}

/// The TrueType data of the Type 42 font `font` with this FID, read once.
pub fn face_by_fid(ip: &mut Interp, font: &PDict, fid: usize) -> Option<Rc<Face>> {
    if let Some(face) = ip.faces.by_fid.get(&fid) {
        return Some(face.clone());
    }
    let face = face(ip, font)?;
    ip.alloc(KEPT_FID_BYTES).ok()?;
    ip.faces.by_fid.insert(fid, face.clone());
    Some(face)
}

/// The TrueType data that `font`, a Type 42 font or a CIDFont, holds now. Fonts with the same data share it: a scaled
/// copy of a font has an FID of its own. A file can also write more glyphs into the strings of a CIDFont between runs of
/// text, and the data read before is then dropped. Data that was not written to is not read again.
pub fn face(ip: &mut Interp, font: &PDict) -> Option<Rc<Face>> {
    let (array, strings) = sfnts(ip, font)?;
    let writes = writes(&array, &strings);
    if let Some(face) = ip
        .faces
        .found
        .get(&array_key(&array))
        .filter(|found| found.writes == writes)
        .and_then(|found| found.face.upgrade())
    {
        return Some(face);
    }
    let len = strings
        .iter()
        .fold(0usize, |len, s| len.saturating_add(s.len & !1));
    let steps = len.div_ceil(DATA_BYTES_PER_STEP) as u64;
    // A kept font is compared with the strings as they are, so finding it again takes no memory.
    for at in (0..ip.faces.read.get(&len).map_or(0, Vec::len)).rev() {
        let Some(face) = ip
            .faces
            .read
            .get(&len)
            .and_then(|faces| faces.get(at))
            .cloned()
        else {
            continue;
        };
        // Each comparison reads the list of strings again.
        ip.charge(steps + strings.len() as u64).ok()?;
        if is_joined(&face.data, &strings) {
            ip.faces.remember(&array, writes, &face);
            return Some(face);
        }
    }
    drop_changed(ip, &array, len)?;
    // One string can be in the array many times, so the data is charged before it is joined.
    ip.alloc(len.saturating_add(KEPT_FACE_BYTES)).ok()?;
    ip.charge(steps).ok()?;
    let data = joined(&strings);
    let hint_reliant = skrifa::FontRef::new(&data)
        .map(|f| f.outline_glyphs().require_interpreter())
        .unwrap_or(false);
    let face = Rc::new(Face {
        data,
        array,
        hint_reliant,
        glyphs: RefCell::default(),
    });
    ip.faces.remember(&face.array, writes, &face);
    ip.faces.read.entry(len).or_default().push(face.clone());
    Some(face)
}

/// Forget the data that was read from `array` before the file changed it. `len` is the length of its data now.
fn drop_changed(ip: &mut Interp, array: &PArr, len: usize) -> Option<()> {
    let Some(old) = ip.faces.by_array.insert(array_key(array), len) else {
        return Some(());
    };
    // The search for the font is work too.
    ip.charge(ip.faces.read.get(&old).map_or(0, Vec::len) as u64 / 16)
        .ok()?;
    let Some(faces) = ip.faces.read.get_mut(&old) else {
        return Some(());
    };
    let Some(at) = faces
        .iter()
        .position(|face| array_key(&face.array) == array_key(array))
    else {
        return Some(());
    };
    let face = faces.remove(at);
    if faces.is_empty() {
        ip.faces.read.remove(&old);
    }
    if Rc::into_inner(face).is_some() {
        // No font with an FID holds the old data, so its memory is free again.
        ip.memory = ip
            .memory
            .saturating_sub(old.saturating_add(KEPT_FACE_BYTES));
    }
    Some(())
}

/// Glyph `gid` of `face` in em units, with its advance.
///
/// The glyph is drawn from its stored points: this port does not run TrueType instructions.
/// When the font is hint-reliant, the conversion records a warning once.
pub fn glyph(ip: &mut Interp, face: &Face, gid: u32) -> Option<Rc<Glyph>> {
    let gid = GlyphId::new(gid);
    if let Some(glyph) = face.glyphs.borrow().get(&gid) {
        return Some(glyph.clone());
    }
    let f = skrifa::FontRef::new(&face.data).ok()?;
    let upem = f64::from(f.head().ok()?.units_per_em()).max(1.0);
    let adv = f
        .glyph_metrics(Size::unscaled(), LocationRef::default())
        .advance_width(gid)
        .map_or(0.0, f64::from)
        / upem;
    if face.hint_reliant {
        warn_once(ip, "some characters were drawn without their font's instructions, which this port does not run");
    }
    let outlines = f.outline_glyphs();
    let mut pen = Pen {
        path: Vec::new(),
        scale: 1.0 / upem,
        cur: (0.0, 0.0),
    };
    if let Some(outline) = outlines.get(gid) {
        let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
        let _ = outline.draw(settings, &mut pen);
    }
    let glyph = ip.made(Glyph {
        cost: pen.path.len() * 4 + 16,
        path: pen.path,
        width: (adv, 0.0),
    });
    // A file can ask for any number of glyphs that the font lacks, so an empty one takes memory too.
    if ip.alloc(KEPT_GLYPH_BYTES).is_ok() {
        face.glyphs.borrow_mut().insert(gid, glyph.clone());
    }
    Some(glyph)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read::font::add_fid;
    use crate::read::interp::PsErr;

    fn interp() -> Interp {
        Interp::new(Vec::new(), (0.0, 0.0), crate::read::Limits::default())
    }

    /// A font dictionary with this TrueType data and no FID.
    fn with_data(data: Vec<u8>) -> PDict {
        let font = PDict::new(1);
        font.put_name(
            b"sfnts",
            Obj::Array(PArr::new(vec![Obj::Str(PStr::new(data), false)]), false),
        );
        font
    }

    /// A font dictionary with this TrueType data and an FID.
    fn font(ip: &mut Interp, data: Vec<u8>) -> PDict {
        let font = with_data(data);
        add_fid(ip, &font);
        font
    }

    /// A two-glyph TrueType font: .notdef (empty) and a 500 × 700 box at x 50, 600 wide, in
    /// 1000 units to the em, optionally carrying `family` as its name-table family.
    fn ttf(family: Option<&str>) -> Vec<u8> {
        let be16 = |v: i32| (v as i16 as u16).to_be_bytes();
        let mut glyph = Vec::new();
        for v in [1, 50, 0, 550, 700, 3] {
            glyph.extend(be16(v));
        }
        glyph.extend([0, 0]); // no instructions
        glyph.extend([1, 1, 1, 1]); // on-curve, long coordinates
        for dx in [50, 500, 0, -500] {
            glyph.extend(be16(dx));
        }
        for dy in [0, 0, 700, 0] {
            glyph.extend(be16(dy));
        }
        let mut head = Vec::new();
        head.extend(0x0001_0000u32.to_be_bytes());
        head.extend(0x0001_0000u32.to_be_bytes());
        head.extend(0u32.to_be_bytes());
        head.extend(0x5F0F_3CF5u32.to_be_bytes());
        head.extend(be16(0));
        head.extend(be16(1000));
        head.extend([0; 16]);
        for v in [0, 0, 600, 700, 0, 8, 2, 0, 0] {
            head.extend(be16(v));
        }
        let mut hhea = 0x0001_0000u32.to_be_bytes().to_vec();
        for v in [800, -200, 0, 600, 0, 0, 550, 1, 0, 0, 0, 0, 0, 0, 0, 2] {
            hhea.extend(be16(v));
        }
        let mut maxp = 0x0000_5000u32.to_be_bytes().to_vec();
        maxp.extend(be16(2));
        let mut hmtx = Vec::new();
        for v in [500, 0, 600, 50] {
            hmtx.extend(be16(v));
        }
        let mut loca = Vec::new();
        for v in [0, 0, glyph.len() as i32 / 2] {
            loca.extend(be16(v));
        }
        let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
            (b"glyf", glyph),
            (b"head", head),
            (b"hhea", hhea),
            (b"hmtx", hmtx),
            (b"loca", loca),
            (b"maxp", maxp),
        ];
        if let Some(family) = family {
            // A minimal format-0 name table: one Macintosh English family record.
            let mut name = Vec::new();
            name.extend(0u16.to_be_bytes());
            name.extend(1u16.to_be_bytes());
            name.extend(18u16.to_be_bytes());
            name.extend(1u16.to_be_bytes());
            name.extend(0u16.to_be_bytes());
            name.extend(0u16.to_be_bytes());
            name.extend(1u16.to_be_bytes());
            name.extend((family.len() as u16).to_be_bytes());
            name.extend(0u16.to_be_bytes());
            name.extend(family.as_bytes());
            tables.push((b"name", name));
        }
        let mut out = 0x0001_0000u32.to_be_bytes().to_vec();
        out.extend(be16(tables.len() as i32));
        out.extend([0; 6]);
        let mut at = 12 + 16 * tables.len();
        let mut body = Vec::new();
        for (tag, data) in &tables {
            out.extend(*tag);
            out.extend(0u32.to_be_bytes());
            out.extend((at as u32).to_be_bytes());
            out.extend((data.len() as u32).to_be_bytes());
            let mut d = data.clone();
            d.resize(data.len().div_ceil(4) * 4, 0);
            at += d.len();
            body.extend(d);
        }
        out.extend(body);
        out
    }

    /// The x of each contour's first point, in thousandths of an em.
    fn starts(glyph: &Glyph) -> Vec<f64> {
        glyph
            .path
            .iter()
            .filter_map(|seg| {
                if let Seg::Move(x, _) = seg {
                    Some((x * 1000.0).round())
                } else {
                    None
                }
            })
            .collect()
    }

    /// A glyph of `gid` drawn from `font`.
    fn drawn(ip: &mut Interp, font: &PDict, gid: u32) -> Rc<Glyph> {
        let face = face(ip, font).expect("the font has TrueType data");
        glyph(ip, &face, gid).expect("the font has the glyph")
    }

    #[test]
    fn truetype_glyphs_are_drawn_from_their_stored_points() {
        let mut ip = interp();
        let font = font(&mut ip, ttf(None));
        let g = drawn(&mut ip, &font, 1);
        assert_eq!(starts(&g), [50.0]);
        assert_eq!(g.width, (0.6, 0.0));
        assert!(ip.warnings.is_empty());

        // A glyph index the font lacks draws nothing.
        let empty = drawn(&mut ip, &font, 99);
        assert!(empty.path.is_empty());
    }

    #[test]
    fn a_hint_reliant_font_is_drawn_from_its_stored_points_with_a_warning() {
        let mut ip = interp();
        let font = font(&mut ip, ttf(Some("MingLiU")));
        let g = drawn(&mut ip, &font, 1);
        assert_eq!(starts(&g), [50.0], "the stored points are drawn");
        let warning = ip
            .warnings
            .iter()
            .find(|w| w.contains("without their font's instructions"));
        assert!(
            warning.is_some(),
            "the skipped instructions are reported: {:?}",
            ip.warnings
        );
        drawn(&mut ip, &font, 1);
        assert_eq!(ip.warnings.len(), 1, "the warning is recorded once");
    }

    #[test]
    fn a_font_whose_data_changes_is_read_again() {
        let mut ip = interp();
        let font = font(&mut ip, ttf(None));
        assert_eq!(starts(&drawn(&mut ip, &font, 1)), [50.0]);
        let memory = ip.memory;
        assert!(face(&mut ip, &font).is_some());
        assert_eq!(ip.memory, memory, "unchanged data is kept once");
        font.put_name(
            b"sfnts",
            Obj::Array(
                PArr::new(vec![Obj::Str(PStr::new(ttf(Some("MingLiU"))), false)]),
                false,
            ),
        );
        assert!(face(&mut ip, &font).is_some());
        assert!(ip.memory > memory, "the other data is kept too");
    }

    /// Each new pair of a size and a CID asks for the font's data.
    #[test]
    fn a_large_cidfont_is_read_once_for_all_its_characters() {
        let mut data = ttf(None);
        data.resize(100 * DATA_BYTES_PER_STEP, 0);
        let font = with_data(data);
        font.put_name(b"CIDFontType", Obj::Int(2));
        let mut ip = interp();
        let mut draw = |cid| {
            let before = ip.steps;
            assert!(crate::read::composite::cid_glyph(&mut ip, &font, cid).is_some());
            ip.steps - before
        };
        assert!(draw(1) > 100, "the data is copied");
        for cid in [1, 2, 3] {
            assert!(draw(cid) < 100, "the data is not read again for CID {cid}");
        }
    }

    /// `makefont` copies a font's dictionary but not its `sfnts` array. A second copy of the data has an array of its own.
    #[test]
    fn unchanged_data_is_compared_once_for_each_array() {
        let mut ip = interp();
        let data = vec![1; 10 * DATA_BYTES_PER_STEP];
        let fonts = [with_data(data.clone()), with_data(data)];
        let mut read = |font: &PDict| {
            let before = ip.steps;
            let face = face(&mut ip, font).expect("the font has data");
            (face, ip.steps - before)
        };
        let (first, steps) = read(&fonts[0]);
        assert!(steps >= 10, "the first read includes a copy");
        assert!(
            read(&fonts[1]).1 >= 10,
            "the first read of the second array includes a comparison"
        );
        for font in [&fonts[0], &fonts[1], &fonts[0]] {
            let (again, steps) = read(font);
            assert!(Rc::ptr_eq(&first, &again));
            assert!(steps < 10, "later reads reuse the face");
        }
        let Some(Obj::Array(second, _)) = fonts[1].get_name(b"sfnts") else {
            panic!("the font has the array")
        };
        assert_eq!(
            Rc::strong_count(&second.buf),
            2,
            "only the font and this test keep the second copy"
        );
    }

    /// `put` and `putinterval` can write through any part of a string or an array, and `put` can replace a string.
    #[test]
    fn every_write_to_font_data_is_noticed() {
        let mut ip = interp();
        let string = PStr::new(vec![0; 100]);
        let array = PArr::new(vec![Obj::Str(string.clone(), false)]);
        let font = PDict::new(1);
        font.put_name(b"sfnts", Obj::Array(array.clone(), false));
        let mut first_byte = || face(&mut ip, &font).expect("the font has data").data[0];
        assert_eq!(first_byte(), 0);
        assert!(string.set(0, 1));
        assert_eq!(first_byte(), 1);
        assert!(string
            .interval(0, 10)
            .is_some_and(|part| part.put_bytes(0, &[2]).is_some()));
        assert_eq!(first_byte(), 2);
        // The new string has been written as often as the one it replaces.
        let other = PStr::new(vec![3; 100]);
        for _ in 0..2 {
            assert!(other.set(1, 3));
        }
        assert_eq!(other.buf.writes(), string.buf.writes());
        assert!(array
            .interval(0, 1)
            .is_some_and(|part| part.set(0, Obj::Str(other, false))));
        assert_eq!(first_byte(), 3);
    }

    #[test]
    fn the_last_array_is_remembered_after_any_number_of_others() {
        let mut ip = interp();
        for _ in 0..=MAX_FOUND {
            let font = with_data(vec![1; 10 * DATA_BYTES_PER_STEP]);
            assert!(face(&mut ip, &font).is_some());
            let steps = ip.steps;
            assert!(face(&mut ip, &font).is_some());
            assert!(ip.steps - steps < 10, "the second read reuses the face");
        }
        assert!(ip.faces.found.len() <= MAX_FOUND);
    }

    #[test]
    fn font_data_over_the_memory_limit_ends_the_text() {
        let mut ip = interp();
        let font = font(&mut ip, ttf(None));
        font.put_name(b"FontType", Obj::Int(42));
        let names = PDict::new(1);
        names.put_name(b"A", Obj::Int(1));
        font.put_name(b"CharStrings", Obj::Dict(names));
        font.put_name(
            b"Encoding",
            Obj::Array(PArr::new(vec![Obj::lit(b"A")]), false),
        );
        ip.gs.font = Some(font);
        let width = |ip: &mut Interp| {
            ip.push(Obj::Str(PStr::new(b"A".to_vec()), false))?;
            crate::read::font::stringwidth(ip)
        };
        let limit = ip.limits.memory;
        // Room for the list of glyphs, not for the font.
        ip.limits.memory = ip.memory + 200;
        assert!(matches!(width(&mut ip), Err(PsErr::Fatal(why)) if why == "out of memory"));
        ip.limits.memory = limit;
        assert!(width(&mut ip).is_ok());
    }

    #[test]
    fn a_glyph_over_the_memory_limit_ends_the_text() {
        let width = |limit: Option<usize>| {
            let mut ip = interp();
            let font = font(&mut ip, ttf(None));
            font.put_name(b"FontType", Obj::Int(42));
            let names = PDict::new(1);
            names.put_name(b"A", Obj::Int(1));
            font.put_name(b"CharStrings", Obj::Dict(names));
            font.put_name(
                b"Encoding",
                Obj::Array(PArr::new(vec![Obj::lit(b"A")]), false),
            );
            ip.limits.memory = limit.unwrap_or(ip.limits.memory);
            ip.gs.font = Some(font);
            ip.push(Obj::Str(PStr::new(b"A".to_vec()), false))
                .expect("the stack has room");
            (crate::read::font::stringwidth(&mut ip), ip.memory)
        };
        let (drawn, memory) = width(None);
        assert!(drawn.is_ok());
        assert!(width(Some(memory)).0.is_ok());
        // Keeping the glyph is the last thing that takes memory.
        assert!(
            matches!(width(Some(memory - 1)).0, Err(PsErr::Fatal(why)) if why == "out of memory")
        );
    }

    #[test]
    fn the_strings_of_a_font_are_charged_before_they_are_copied() {
        let thousand = |key: &[u8], obj: Obj| {
            let font = PDict::new(2);
            font.put_name(b"CIDFontType", Obj::Int(2));
            font.put_name(key, Obj::Array(PArr::new(vec![obj; 1000]), false));
            font
        };
        let empty = || Obj::Str(PStr::new(Vec::new()), false);
        for (font, drawn) in [
            (thousand(b"sfnts", empty()), true),
            (thousand(b"sfnts", Obj::Null), false),
        ] {
            let mut ip = interp();
            assert_eq!(face(&mut ip, &font).is_some(), drawn);
            assert_eq!(ip.steps, 1000, "a step for each object");
        }
        let mut ip = interp();
        assert!(
            crate::read::composite::cid_glyph(&mut ip, &thousand(b"CIDMap", empty()), 1).is_none()
        );
        assert_eq!(
            ip.steps, 1000,
            "the strings of a CIDMap are copied for each character too"
        );

        // The storage of this string is gone, so that joining it a thousand times would make nothing.
        let long = PStr {
            len: ip.limits.memory / 1000 + 2,
            ..PStr::new(Vec::new())
        };
        assert!(face(&mut ip, &thousand(b"sfnts", Obj::Str(long, false))).is_none());
        assert!(matches!(ip.alloc(0), Err(PsErr::Fatal(why)) if why == "out of memory"));
    }

    #[test]
    fn data_written_into_a_font_replaces_what_was_read_from_it() {
        let mut ip = interp();
        assert!(
            face(&mut ip, &with_data(vec![200; 1000])).is_some(),
            "another font of the same length"
        );
        let string = PStr::new(vec![0; 1000]);
        let font = PDict::new(1);
        font.put_name(
            b"sfnts",
            Obj::Array(PArr::new(vec![Obj::Str(string.clone(), false)]), false),
        );
        assert!(face(&mut ip, &font).is_some());
        let (memory, steps) = (ip.memory, ip.steps);
        for version in 1..=100 {
            string.buf.borrow_mut()[0] = version;
            assert_eq!(
                face(&mut ip, &font).expect("the font has data").data[0],
                version
            );
        }
        assert_eq!(ip.memory, memory, "one version is kept");
        assert_eq!(
            ip.steps - steps,
            100 * 6,
            "the list, two comparisons and a copy"
        );

        // A longer string in place of the first one.
        let Some(Obj::Array(array, _)) = font.get_name(b"sfnts") else {
            panic!("the font has the array")
        };
        assert!(array.set(0, Obj::Str(PStr::new(vec![7; 2000]), false)));
        assert!(face(&mut ip, &font).is_some());
        assert_eq!(ip.memory - memory, 1000, "the shorter version is dropped");
        assert_eq!(ip.faces.read.len(), 2, "the lengths 1000 and 2000");
        assert!(array.set(0, Obj::Str(string.clone(), false)));
        assert!(face(&mut ip, &font).is_some());
        assert_eq!(ip.memory, memory);
        assert_eq!(ip.faces.read.len(), 1, "no font of 2000 bytes is left");

        // A font with an FID keeps the data it was first drawn with.
        let first = face_by_fid(&mut ip, &font, 1).expect("the font has data");
        let memory = ip.memory;
        string.buf.borrow_mut()[0] = 101;
        assert_eq!(
            face(&mut ip, &font).expect("the font has data").data[0],
            101
        );
        assert_eq!(first.data[0], 100);
        assert_eq!(ip.memory - memory, 1000 + KEPT_FACE_BYTES);
    }

    #[test]
    fn glyphs_that_the_font_lacks_take_memory_when_they_are_kept() {
        let mut ip = interp();
        let font = font(&mut ip, ttf(None));
        let face = face(&mut ip, &font).expect("the font has TrueType data");
        let memory = ip.memory;
        for gid in 100..110 {
            assert!(glyph(&mut ip, &face, gid).is_some_and(|glyph| glyph.path.is_empty()));
        }
        assert_eq!(ip.memory - memory, 10 * KEPT_GLYPH_BYTES);
    }

    #[test]
    fn each_comparison_reads_the_list_of_strings_again() {
        let mut ip = interp();
        for byte in 0..3 {
            assert!(face(&mut ip, &with_data(vec![byte; 100])).is_some());
        }
        let mut strings = vec![Obj::Str(PStr::new(Vec::new()), false); 999];
        strings.push(Obj::Str(PStr::new(vec![9; 100]), false));
        let font = PDict::new(1);
        font.put_name(b"sfnts", Obj::Array(PArr::new(strings), false));
        let steps = ip.steps;
        assert!(face(&mut ip, &font).is_some());
        assert_eq!(
            ip.steps - steps,
            1000 + 3 * 1001 + 1,
            "the list, three comparisons and a copy"
        );
    }

    /// An EPS file can hold a subset of a font for each run of its text.
    #[test]
    fn a_file_with_many_fonts_joins_the_data_of_each_once() {
        let mut ip = interp();
        let fonts: Vec<PDict> = (1..=300).map(|len| with_data(vec![0; 2 * len])).collect();
        for font in &fonts {
            assert!(face(&mut ip, font).is_some());
        }
        let memory = ip.memory;
        for (fid, font) in fonts.iter().enumerate() {
            let first = face_by_fid(&mut ip, font, fid).expect("the font has data");
            // The FID alone finds it again.
            let again = face_by_fid(&mut ip, &PDict::new(1), fid).expect("the font has been read");
            assert!(Rc::ptr_eq(&first, &again));
        }
        assert_eq!(ip.memory - memory, 300 * KEPT_FID_BYTES);
    }

    /// `getinterval` gives a part of an array that shares its storage.
    #[test]
    fn fonts_whose_data_starts_in_one_array_are_both_kept() {
        let mut ip = interp();
        let string = |byte| Obj::Str(PStr::new(vec![byte; 100]), false);
        let whole = PArr::new(vec![string(1), string(2)]);
        let part = PArr {
            len: 1,
            ..whole.clone()
        };
        let fonts = [whole, part].map(|array| {
            let font = PDict::new(1);
            font.put_name(b"sfnts", Obj::Array(array, false));
            font
        });
        let mut read = || {
            fonts
                .each_ref()
                .map(|font| face(&mut ip, font).expect("the font has data"))
        };
        let (first, again) = (read(), read());
        assert!(first
            .iter()
            .zip(&again)
            .all(|(first, again)| Rc::ptr_eq(first, again)));
    }

    #[test]
    fn a_kept_font_takes_memory_besides_its_data() {
        let mut ip = interp();
        let memory = ip.memory;
        assert!(face(&mut ip, &with_data(ttf(None))).is_some());
        assert_eq!(ip.memory - memory, ttf(None).len() + KEPT_FACE_BYTES);
    }

    #[test]
    fn data_that_does_not_fit_in_memory_is_compared_but_not_joined() {
        let mut ip = interp();
        let len = 10 * DATA_BYTES_PER_STEP;
        let parts = |parts: &[&[u8]]| {
            let font = PDict::new(1);
            let strings = parts
                .iter()
                .map(|part| Obj::Str(PStr::new(part.to_vec()), false))
                .collect();
            font.put_name(b"sfnts", Obj::Array(PArr::new(strings), false));
            font
        };
        let (half, zeros) = (vec![0; len / 2], vec![0; len]);
        let kept = face(&mut ip, &parts(&[&zeros])).expect("the data fits");
        ip.limits.memory = ip.memory;
        let padded = [half.as_slice(), &[9]].concat();
        let again =
            face(&mut ip, &parts(&[&padded, &half])).expect("the kept font takes no memory");
        assert!(
            Rc::ptr_eq(&kept, &again),
            "the last byte of an odd string is padding"
        );

        let steps = ip.steps;
        let other = [&half[1..], &[1]].concat();
        assert!(face(&mut ip, &parts(&[&half, &other])).is_none());
        assert_eq!(ip.steps - steps, 2 + 12, "the two strings and a comparison");
    }

    #[test]
    fn reading_font_data_again_counts_as_work() {
        let mut ip = interp();
        let ten_steps = 10 * DATA_BYTES_PER_STEP;
        let read = [
            (0, ten_steps, 10, "one copy"),
            (
                0,
                ten_steps,
                11,
                "a comparison, which reads the string again",
            ),
            (1, ten_steps, 21, "a comparison with other data and a copy"),
            (1, ten_steps, 11, "one comparison, with the font read last"),
            (0, ten_steps, 22, "a comparison with each font"),
            (0, 100, 1, "a copy of a short font"),
            (0, 100, 2, "a comparison of a short font"),
        ];
        for (byte, len, steps, why) in read {
            let before = ip.steps;
            assert!(face(&mut ip, &with_data(vec![byte; len])).is_some());
            assert_eq!(ip.steps - before, steps + 1, "{why}, of one string");
        }
        ip.limits.steps = ip.steps;
        assert!(face(&mut ip, &with_data(vec![0; 100])).is_none());
    }
}
