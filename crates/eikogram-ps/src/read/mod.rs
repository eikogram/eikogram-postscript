//! Reading EPS: a PostScript interpreter that runs the program and writes what it paints as a
//! one-page PDF the size of its bounding box, in vector form with its colours kept (CMYK stays
//! CMYK), so an app can show and print it as a placed PDF.
//!
//! The interpreter is ported from the `craft-ps` crate of `craft-libs` (`crates/ps`, commit
//! `f8b339fc4a1ce9ad96d4361479ec1b517476a1c5`), Copyright (c) 2026 ArtCraft Team and the
//! craft-libs contributors, licensed under MIT OR Apache-2.0 (see `NOTICE` in this crate for
//! the licence texts and provenance). The port keeps the upstream behaviour, limits and work
//! accounting, and reads the EPS container through this crate's [`crate::eps`] port of
//! `craft-eps` instead of depending on it. The crate's panic-free lint gate still denies
//! `panic!`, `unwrap` and `expect` here; indexing and arithmetic, which the upstream code
//! uses throughout, are allowed on this module so the port keeps the upstream shape.
//!
//! Written from the PostScript Language Reference (third edition), the EPS specification, the
//! Type 1 Font Format and Adobe Technical Notes 5012 (Type 42), 5176 (CFF) and 5177 (Type 2
//! charstrings).
//! Covered: the language (Level 3 operators EPS files use), paths, painting, clipping, device and
//! Separation/DeviceN/Indexed colour, sampled images with the standard filters, smooth shadings
//! (axial, radial, function-based, triangle and patch meshes), shading and tiling patterns, and
//! text in Type 1, Type 3, Type 42 and CFF fonts (`StartData`), CIDFonts and composite fonts
//! through CMaps, written horizontally or vertically.
//!
//! Not covered: Level 2 binary tokens, CIDFontType 0 with Type 1 charstrings, CIDFontType 1 and
//! the old composite FMapTypes other than 2 and 9. TrueType instructions: upstream runs the
//! instructions of the few Type 42 fonts that need them through a vendored skrifa fork
//! (`craft-font-instructions` + `craft-skrifa`); those crates are not on crates.io, so this port
//! draws the stored points with `skrifa` and warns, once per conversion, when a font's outlines
//! are hint-reliant. Every other feature the upstream interpreter covers is ported unchanged.
//!
//! # Limits
//!
//! [`Limits`] bounds one conversion: `steps` and `memory` default to 50 million steps and
//! 1 GiB (20 million and 256 MiB on wasm32). Every operator charges the work it does in
//! proportion to its operands (elements copied or searched, path segments, glyphs, samples)
//! against `steps` as it goes, and every byte read or decoded at any filter level counts too, so
//! the step limit bounds run time; `memory` bounds everything a conversion makes, copies
//! included. Real EPS files use at most a few million steps and tens of megabytes. By default a
//! program that fails or exceeds `steps` or `memory` before painting anything gives `Err`;
//! setting `keep_unpainted` returns a blank page with the warning instead. One that fails later
//! keeps what it painted (with a warning).

mod cff;
mod cff_strings;
mod composite;
mod encodings;
mod font;
mod gstate;
mod interp;
pub mod lex;
mod obj;
mod ops;
mod pdf;
mod scan;
mod source;
mod type1;
mod type42;

use crate::eps::{
    postscript_section as shared_postscript_section, Comments, Kind, MAX_EXTENDED_HEADER,
};

pub use interp::{FallbackFont, Limits};

/// A converted EPS.
#[derive(Debug)]
pub struct Converted {
    /// A one-page PDF of the bounding box.
    pub pdf: Vec<u8>,
    /// The bounding box in points (x0, y0, x1, y1).
    pub bbox: [f64; 4],
    /// Things the program did that weren't drawn (unsupported features).
    pub warnings: Vec<String>,
    /// The work and memory the conversion used, as [`Limits`] counts them.
    pub steps: u64,
    /// The memory the conversion used, in bytes.
    pub memory: usize,
}

/// The PostScript part of an EPS (inside a DOS EPS binary header, when there is one).
pub fn postscript_section(bytes: &[u8]) -> &[u8] {
    shared_postscript_section(bytes).unwrap_or(&[])
}

/// The bounding box from the DSC comments: the high-resolution one when it is valid.
pub fn bounding_box(ps: &[u8]) -> Option<[f64; 4]> {
    Comments::read_with_header_limit(ps, MAX_EXTENDED_HEADER).page_box()
}

/// An EPS file (plain, or DOS EPS with a binary header)?
pub fn is_eps(bytes: &[u8]) -> bool {
    crate::eps::sniff(bytes).is_some_and(|file| file.kind == Kind::Eps)
}

/// How many converted EPS files are kept.
const CACHE_ENTRIES: usize = 64;

type Cache = std::collections::HashMap<(u64, usize), Option<std::sync::Arc<Vec<u8>>>>;

fn cache() -> &'static std::sync::Mutex<Cache> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Cache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(Cache::new()))
}

/// [`eps_to_pdf`] with the default limits, remembered by content: the screen, thumbnails and
/// every export convert an EPS once. None when it can't be converted (callers show its preview).
pub fn cached_pdf(eps: &[u8]) -> Option<std::sync::Arc<Vec<u8>>> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    eps.hash(&mut h);
    let key = (h.finish(), eps.len());
    if let Some(hit) = cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
    {
        return hit.clone();
    }
    // Convert outside the lock: other EPS files keep drawing meanwhile.
    let pdf = eps_to_pdf(eps, Limits::default())
        .ok()
        .map(|c| std::sync::Arc::new(c.pdf));
    let mut c = cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if c.len() >= CACHE_ENTRIES {
        c.clear();
    }
    c.insert(key, pdf.clone());
    pdf
}

/// Run an EPS and write what it paints as PDF. `Err` when it isn't an EPS with a bounding box,
/// or when it fails before painting and `limits.keep_unpainted` is false.
pub fn eps_to_pdf(bytes: &[u8], limits: Limits) -> Result<Converted, String> {
    let ps = postscript_section(bytes);
    if !ps.starts_with(b"%!") {
        return Err("not PostScript".into());
    }
    let bbox = bounding_box(ps).ok_or("the EPS has no bounding box")?;
    let mut ip = interp::Interp::new(ps.to_vec(), (bbox[0], bbox[1]), limits);
    let result = ip.run();
    let mut warnings = std::mem::take(&mut ip.warnings);
    warnings.dedup();
    if let Err(e) = result {
        // What was painted before an error is kept (the rest of the page is lost, as on a
        // printer); with nothing painted, the caller falls back to the preview.
        if !ip.out.painted && !limits.keep_unpainted {
            return Err(e);
        }
        warnings.push(e);
    }
    let size = (bbox[2] - bbox[0], bbox[3] - bbox[1]);
    let (steps, memory) = (ip.steps, ip.memory);
    Ok(Converted {
        pdf: ip.out.finish(size),
        bbox,
        warnings,
        steps,
        memory,
    })
}

/// Run an EPS and project what it paints into the Eikogram Drawing Model.
///
/// The EPS is converted to its one-page PDF ([`eps_to_pdf`]) and that PDF is projected
/// through `eikogram-pdf`. The byte-level PDF keeps vectors, CMYK and Separation or
/// DeviceN spot colours; the Drawing Model cannot carry all of that, so every loss the
/// PDF projection records is kept in the returned
/// [`ProjectedDrawing`](crate::ProjectedDrawing)'s [`LossReport`](::eikogram::LossReport)
/// (for example `color-space-cmyk`, `color-space-unsupported`, pattern and shading
/// fills, font facts), together with one `interp-warning` entry for each entry of
/// [`Converted::warnings`] (an unsupported operator or feature the program used, never
/// dropped silently).
///
/// A conversion that cannot run, a PDF that does not parse, or a page that cannot be
/// projected answers `Err` with a [`LossReport`](::eikogram::LossReport) (`eps-error`,
/// `pdf-parse`, or the projection's own code).
///
/// Requires the `drawing` feature (which enables `read`).
#[cfg(feature = "drawing")]
pub fn eps_to_drawing(
    bytes: &[u8],
    limits: Limits,
) -> Result<crate::ProjectedDrawing, ::eikogram::LossReport> {
    let converted = eps_to_pdf(bytes, limits)
        .map_err(|error| ::eikogram::LossReport::loss("eps-error", error))?;
    let document = eikogram_pdf::parse(&converted.pdf)
        .map_err(|error| ::eikogram::LossReport::loss("pdf-parse", error.to_string()))?;
    let projected = eikogram_pdf::document_to_drawing(&document)?;
    let mut loss = projected.loss;
    for warning in &converted.warnings {
        loss.push("interp-warning", warning.clone());
    }
    Ok(crate::ProjectedDrawing {
        drawing: projected.drawing,
        loss,
    })
}

#[cfg(test)]
mod tests;
