//! The eikogram projection: the PostScript page model <-> Eikogram Drawing
//! Model.
//!
//! Two directions live here:
//!
//! * **to drawing** — [`postscript_to_drawing`] / [`document_to_drawing`] and
//!   the [`ToDrawing`] impl on [`Document`]: interprets the PostScript
//!   operator stream (`newpath`, `moveto`, `lineto`, `rlineto`, `curveto`,
//!   `rcurveto`, `arc`/`arcn`, `closepath`, `fill`, `stroke`, `clip`,
//!   `setrgbcolor`, `setgray`, `setlinewidth`, `setlinecap`, `setlinejoin`,
//!   `setmiterlimit`, `setdash`, `translate`, `scale`, `rotate`, `concat`,
//!   `gsave`/`grestore`, `findfont`/`scalefont`/`setfont`/`show`) and
//!   produces the Eikogram drawing vocabulary: resolved y-down output-space
//!   geometry, resolved fills/strokes, text runs, and clip definitions.
//!
//! * **from drawing** — [`drawing_to_document`] / [`drawing_to_postscript`]
//!   and the [`FromDrawing`] impl on [`Document`]: lowers an
//!   [`eikogram::Drawing`] into a one-page PostScript document and its
//!   source bytes.
//!
//! # Geometry convention
//!
//! PostScript user space is y-up with the origin at the lower-left of the
//! page; the Eikogram Drawing Model is y-down output space. The page
//! bounding box (`%%HiResBoundingBox`, else `%%BoundingBox`) supplies the
//! canvas: `x_out = x - llx`, `y_out = ury - y`, with the CTM applied first.
//! Lengths (stroke width, dash lengths, font height) are scaled by the CTM.
//! The inverse lowering emits `y_ps = height - y_out` on a page whose
//! bounding box is `[0 0 width height]`. The standard PostScript
//! `translate 0 height` + `scale 1 -1` y-flip idiom therefore maps back to
//! the authored y-down coordinates exactly.
//!
//! # Losses (loud, never silent)
//!
//! Every projection carries an [`eikogram::LossReport`]: the trait methods
//! answer `Ok` only when nothing was lost; the free functions return the
//! partial drawing or document paired with its loss report.
//!
//! Stable loss codes emitted by the page-to-drawing direction:
//!
//! | code | meaning |
//! |---|---|
//! | `parse` | the source failed to tokenize or parse |
//! | `no-pages` | the document has no page to project |
//! | `page-multiple` | the document has more than one page; only the first is projected |
//! | `page-bbox-defaulted` | no bounding box; the default Letter page size is used |
//! | `page-bbox-invalid` | degenerate bounding box; the default page size is used |
//! | `operator-unsupported` | PostScript operator not interpreted |
//! | `operator-malformed` | operand count/type did not match the operator |
//! | `fill-rule` | `eofill` even-odd fill rule not carried |
//! | `clip-fill-rule` | `eoclip` even-odd clip rule not carried |
//! | `clip-intersection` | a clip intersecting an active clip |
//! | `color-space-cmyk` | `setcmykcolor` approximated as sRGB |
//! | `color-space-hsb` | `sethsbcolor` approximated as sRGB |
//! | `line-cap`, `line-join` | invalid `setlinecap` / `setlinejoin` code |
//! | `dash-phase` | non-zero `setdash` offset not carried |
//! | `graphics-state-underflow` | `grestore` without a matching `gsave` |
//! | `font-missing` | `scalefont` / `setfont` without a font on the stack |
//! | `text-no-font` | `show` without a selected font |
//! | `text-no-position` | `show` without a current point |
//! | `text-advance` | path/text continues from an unknown glyph advance |
//! | `text-encoding` | non-UTF-8 text bytes decoded lossily |
//! | `text-transform` | text matrix with shear, non-uniform scale, or reflection |
//! | `text-rotation-rounded` | non-whole-degree text rotation rounded |
//! | `stroke-width-nonuniform` | non-uniform CTM scale on a stroke |
//! | `path-no-current-point` | relative path operator without a current point |
//! | `arc-approximated` | `arc` / `arcn` approximated by cubic Béziers |
//!
//! Stable loss codes emitted by the drawing-to-PostScript direction:
//! `canvas-invalid` (a refusal: no page can be formed), `canvas-scale`,
//! `canvas-flag`, `shape-approximated` (shapes lowered as paths),
//! `empty-path`, `empty-paint`, `paint-split` (a run carrying both fill and
//! stroke lowers to two operators), `fill-pattern-unsupported`,
//! `hatch-pattern-unsupported`, `gradient-fill-unsupported`,
//! `paint-opacity-unsupported`, `stroke-none-with-zero-width`,
//! `arc-approximated`, `run-provenance`, `run-device-paint`, `run-scale`,
//! `clip-missing`, `clip-redefined`, `clip-unused`,
//! `clip-reset-unsupported`, `clip-from-path-unsupported`,
//! `raster-pattern-unsupported`, `image-unsupported`,
//! `bare-rect-unsupported`, `text-style`, `text-anchor`, `text-baseline`,
//! `text-native`, `text-device-run`, `font-defaulted`, `text-font-height`,
//! `text-paint`, `non-finite`, `group-close-mismatch`, `group-unclosed`,
//! `state-pop-mismatch`, `state-underflow`, `state-unclosed`.
//!
//! `gradient-fill-unsupported` and `paint-opacity-unsupported` are emitted
//! only when the `gradients` feature is enabled.
//!
//! # Boundaries
//!
//! This is the only place the PostScript page model and the Drawing meet.
//! The Eikogram Drawing Model carries no PostScript concepts.

use std::collections::{HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, TAU};

use crate::dsc::Header;
use ::eikogram::{
    Arrangement, BaselineMode, Canvas, ClipDef, ClipShape, Color, CoordJoin, Dash, Draw, DrawBody,
    Drawing, Fill, FillStyle, FromDrawing, Item, LineCap, LineJoin, LossReport, Matrix, PathDraw,
    PathGeometry, PathPaint, Preamble, Segment, ShapeKind, Stroke, TextAnchor, TextDraw, ToDrawing,
    Width,
};

use crate::model::{page_header, Document, Op, Page};

// ---------------------------------------------------------------------------
// The projection results.
// ---------------------------------------------------------------------------

/// The result of a page-to-drawing projection: the (possibly partial)
/// drawing plus the report of everything the drawing model could not carry.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedDrawing {
    pub drawing: Drawing,
    pub loss: LossReport,
}

/// The result of a drawing-to-PostScript lowering: the document model plus
/// the report of everything PostScript could not express faithfully.
#[derive(Debug)]
pub struct LoweredDocument {
    pub document: Document,
    pub loss: LossReport,
}

// ---------------------------------------------------------------------------
// Public projection entry points.
// ---------------------------------------------------------------------------

/// Parses PostScript source and projects it into an Eikogram Drawing,
/// returning the drawing together with its loss report.
///
/// # Errors
///
/// Returns a [`LossReport`] when the source does not parse or the
/// document has no page.
pub fn postscript_to_drawing(source: &str) -> Result<ProjectedDrawing, LossReport> {
    let document =
        Document::parse(source).map_err(|error| LossReport::loss("parse", error.to_string()))?;
    document_to_drawing(&document)
}

/// Projects a parsed PostScript document's first page into an Eikogram
/// Drawing, returning the drawing even when lossy together with the loss
/// report.
///
/// # Errors
///
/// Returns a [`LossReport`] when the document has no page.
pub fn document_to_drawing(document: &Document) -> Result<ProjectedDrawing, LossReport> {
    let Some(page) = document.pages.first() else {
        return Err(LossReport::loss(
            "no-pages",
            "the document has no page to project",
        ));
    };
    let mut loss = LossReport::faithful();
    if document.pages.len() > 1 {
        loss.push(
            "page-multiple",
            format!(
                "the document has {} pages; only the first page is projected",
                document.pages.len()
            ),
        );
    }
    let viewport = viewport_for(&document.header, &mut loss);
    let (items, page_loss) = Projector::new(viewport).run(page);
    loss.merge(page_loss);
    Ok(ProjectedDrawing {
        drawing: Drawing {
            canvas: canvas_for(viewport),
            items,
        },
        loss,
    })
}

/// Projects one page of a parsed PostScript document into an Eikogram
/// Drawing, returning the drawing together with its loss report.
///
/// # Errors
///
/// Returns a [`LossReport`] when `index` names no page, or when the source
/// document has no usable page size.
pub fn page_to_drawing(document: &Document, index: usize) -> Result<ProjectedDrawing, LossReport> {
    let Some(page) = document.pages.get(index) else {
        return Err(LossReport::loss(
            "no-pages",
            format!(
                "page {index} does not exist (the document has {} pages)",
                document.pages.len()
            ),
        ));
    };
    let mut loss = LossReport::faithful();
    let viewport = viewport_for(&document.header, &mut loss);
    let (items, page_loss) = Projector::new(viewport).run(page);
    loss.merge(page_loss);
    Ok(ProjectedDrawing {
        drawing: Drawing {
            canvas: canvas_for(viewport),
            items,
        },
        loss,
    })
}

/// Lowers an Eikogram Drawing into a one-page PostScript document plus its
/// loss report.
///
/// # Errors
///
/// Returns a [`LossReport`] when the canvas cannot form a page (a non-finite
/// or non-positive canvas).
pub fn drawing_to_document(drawing: &Drawing) -> Result<LoweredDocument, LossReport> {
    let canvas = &drawing.canvas;
    if !canvas.width.is_finite()
        || !canvas.height.is_finite()
        || canvas.width <= 0.0
        || canvas.height <= 0.0
    {
        return Err(LossReport::loss(
            "canvas-invalid",
            format!(
                "canvas dimensions {} x {} cannot form a PostScript page",
                canvas.width, canvas.height
            ),
        ));
    }
    let mut lowerer = Lowerer::new(canvas.height);
    if canvas.scale != 1 {
        lowerer.loss.push(
            "canvas-scale",
            format!(
                "the canvas scale {} is not carried into a PostScript page",
                canvas.scale
            ),
        );
    }
    if canvas.degenerate_y_repair {
        lowerer.loss.push(
            "canvas-flag",
            "degenerate_y_repair is not carried into PostScript",
        );
    }
    if canvas.alias_namespace {
        lowerer.loss.push(
            "canvas-flag",
            "alias_namespace is not carried into PostScript",
        );
    }
    let preamble = canvas.preamble;
    let has_preamble = preamble.tx != 0.0 || preamble.ty != 0.0;
    if has_preamble {
        lowerer.emit(Op::Gsave);
        lowerer.emit(Op::Translate {
            tx: preamble.tx,
            ty: -preamble.ty,
        });
        lowerer.open.push(OpenKind::State);
    }
    lowerer.emit_items(&drawing.items);
    lowerer.close_open();
    let document = Document {
        header: page_header(canvas.width, canvas.height),
        pages: vec![Page::new(lowerer.ops)],
    };
    Ok(LoweredDocument {
        document,
        loss: lowerer.loss,
    })
}

/// Lowers an Eikogram Drawing into PostScript source bytes, refusing any
/// loss.
///
/// # Errors
///
/// Returns the [`LossReport`] listing everything PostScript cannot express
/// faithfully (or the canvas refusal).
pub fn drawing_to_postscript(drawing: &Drawing) -> Result<Vec<u8>, LossReport> {
    let lowered = drawing_to_document(drawing)?;
    if lowered.loss.is_faithful() {
        Ok(lowered.document.to_source())
    } else {
        Err(lowered.loss)
    }
}

/// Serializes a PostScript document model to source bytes.
#[must_use]
pub fn document_to_postscript(document: &Document) -> Vec<u8> {
    document.to_source()
}

// ---------------------------------------------------------------------------
// The eikogram projection contract.
// ---------------------------------------------------------------------------

impl ToDrawing for Document {
    fn to_drawing(&self) -> Result<Drawing, LossReport> {
        let projected = document_to_drawing(self)?;
        if projected.loss.is_faithful() {
            Ok(projected.drawing)
        } else {
            Err(projected.loss)
        }
    }
}

impl FromDrawing for Document {
    fn from_drawing(drawing: &Drawing) -> Result<Self, LossReport> {
        let lowered = drawing_to_document(drawing)?;
        if lowered.loss.is_faithful() {
            Ok(lowered.document)
        } else {
            Err(lowered.loss)
        }
    }
}

// ---------------------------------------------------------------------------
// Small numeric helpers (PostScript affine convention: [a b c d tx ty]).
// ---------------------------------------------------------------------------

/// `mul(a, b)` applies `a` and then `b`.
fn mul(a: &Matrix, b: &Matrix) -> Matrix {
    Matrix {
        m11: a.m11 * b.m11 + a.m12 * b.m21,
        m12: a.m11 * b.m12 + a.m12 * b.m22,
        m21: a.m21 * b.m11 + a.m22 * b.m21,
        m22: a.m21 * b.m12 + a.m22 * b.m22,
        dx: a.dx * b.m11 + a.dy * b.m21 + b.dx,
        dy: a.dx * b.m12 + a.dy * b.m22 + b.dy,
    }
}

fn apply(m: &Matrix, x: f64, y: f64) -> (f64, f64) {
    (m.m11 * x + m.m21 * y + m.dx, m.m12 * x + m.m22 * y + m.dy)
}

fn apply_linear(m: &Matrix, x: f64, y: f64) -> (f64, f64) {
    (m.m11 * x + m.m21 * y, m.m12 * x + m.m22 * y)
}

fn unit_to_u8(value: f64) -> u8 {
    let channel = (value * 255.0).round();
    if channel.is_nan() || channel <= 0.0 {
        0
    } else if channel >= 255.0 {
        255
    } else {
        channel as u8
    }
}

fn cmyk_to_color(cyan: f64, magenta: f64, yellow: f64, key: f64) -> Color {
    let red = (1.0 - cyan) * (1.0 - key);
    let green = (1.0 - magenta) * (1.0 - key);
    let blue = (1.0 - yellow) * (1.0 - key);
    Color::new(unit_to_u8(red), unit_to_u8(green), unit_to_u8(blue))
}

fn hsb_to_color(hue: f64, saturation: f64, brightness: f64) -> Color {
    let sector = (hue.rem_euclid(1.0) * 6.0) % 6.0;
    let s = saturation.clamp(0.0, 1.0);
    let v = brightness.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - (sector % 2.0 - 1.0).abs());
    let m = v - c;
    let (red, green, blue) = match sector as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Color::new(
        unit_to_u8(red + m),
        unit_to_u8(green + m),
        unit_to_u8(blue + m),
    )
}

// ---------------------------------------------------------------------------
// Page size and viewport.
// ---------------------------------------------------------------------------

const DEFAULT_PAGE_WIDTH: f64 = 612.0;
const DEFAULT_PAGE_HEIGHT: f64 = 792.0;

/// The bounding-box-to-output-space mapping: translate away from `llx` and
/// flip the PostScript y axis around the bounding-box top (`ury`).
#[derive(Clone, Copy, Debug)]
struct Viewport {
    llx: f64,
    ury: f64,
    width: f64,
    height: f64,
}

impl Viewport {
    fn output(&self, px: f64, py: f64) -> (f64, f64) {
        (px - self.llx, self.ury - py)
    }
}

fn default_viewport() -> Viewport {
    Viewport {
        llx: 0.0,
        ury: DEFAULT_PAGE_HEIGHT,
        width: DEFAULT_PAGE_WIDTH,
        height: DEFAULT_PAGE_HEIGHT,
    }
}

fn viewport_for(header: &Header, loss: &mut LossReport) -> Viewport {
    let bbox = header.hires_bounding_box.or(header.bounding_box);
    match bbox {
        Some([llx, lly, urx, ury])
            if [llx, lly, urx, ury].iter().all(|value| value.is_finite())
                && urx > llx
                && ury > lly =>
        {
            Viewport {
                llx,
                ury,
                width: urx - llx,
                height: ury - lly,
            }
        }
        Some(_) => {
            loss.push(
                "page-bbox-invalid",
                "the document bounding box is degenerate; the default page size is used",
            );
            default_viewport()
        }
        None => {
            loss.push(
                "page-bbox-defaulted",
                "the document has no bounding box; the default page size is used",
            );
            default_viewport()
        }
    }
}

fn canvas_for(viewport: Viewport) -> Canvas {
    Canvas {
        width: viewport.width,
        height: viewport.height,
        preamble: Preamble { tx: 0.0, ty: 0.0 },
        degenerate_y_repair: false,
        alias_namespace: false,
        scale: 1,
    }
}

// ---------------------------------------------------------------------------
// Drawing-side projector: PostScript operator stream -> display list.
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct State {
    ctm: Matrix,
    color: Color,
    line_width: f64,
    line_cap: u8,
    line_join: u8,
    miter_limit: f64,
    dash: Vec<f64>,
    font: Option<(String, f64)>,
    clip: Option<u32>,
}

impl Default for State {
    fn default() -> Self {
        State {
            ctm: Matrix::identity(),
            color: Color::black(),
            line_width: 1.0,
            line_cap: 0,
            line_join: 0,
            miter_limit: 10.0,
            dash: Vec::new(),
            font: None,
            clip: None,
        }
    }
}

struct Projector {
    viewport: Viewport,
    state: State,
    stack: Vec<State>,
    path: Vec<Segment>,
    current: Option<(f64, f64)>,
    subpath_start: Option<(f64, f64)>,
    items: Vec<Item>,
    loss: LossReport,
    found_font: Option<String>,
    scaled_font: Option<(String, f64)>,
    next_clip: u32,
    text_merge: Option<usize>,
    advance_unknown: bool,
}

impl Projector {
    fn new(viewport: Viewport) -> Self {
        Projector {
            viewport,
            state: State::default(),
            stack: Vec::new(),
            path: Vec::new(),
            current: None,
            subpath_start: None,
            items: Vec::new(),
            loss: LossReport::faithful(),
            found_font: None,
            scaled_font: None,
            next_clip: 0,
            text_merge: None,
            advance_unknown: false,
        }
    }

    fn run(mut self, page: &Page) -> (Vec<Item>, LossReport) {
        for op in &page.ops {
            self.operation(op);
        }
        (self.items, self.loss)
    }

    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        let (px, py) = apply(&self.state.ctm, x, y);
        self.viewport.output(px, py)
    }

    fn note_advance(&mut self) {
        if self.advance_unknown {
            self.loss.push(
                "text-advance",
                "a path operation continues from a text advance the drawing model does not carry",
            );
            self.advance_unknown = false;
        }
    }

    fn current_point(&mut self) -> (f64, f64) {
        self.note_advance();
        match self.current {
            Some(point) => point,
            None => {
                self.loss.push(
                    "path-no-current-point",
                    "a relative path operator ran without a current point; (0, 0) is used",
                );
                (0.0, 0.0)
            }
        }
    }

    fn move_to(&mut self, x: f64, y: f64) {
        let (ox, oy) = self.point(x, y);
        self.path.push(Segment::MoveTo { x: ox, y: oy });
        self.current = Some((x, y));
        self.subpath_start = Some((x, y));
        self.advance_unknown = false;
    }

    fn line_to(&mut self, x: f64, y: f64) {
        self.note_advance();
        if self.current.is_none() {
            self.move_to(x, y);
            return;
        }
        let (ox, oy) = self.point(x, y);
        self.path.push(Segment::LineTo { x: ox, y: oy });
        self.current = Some((x, y));
    }

    fn curve_to(&mut self, c1: (f64, f64), c2: (f64, f64), end: (f64, f64)) {
        self.note_advance();
        if self.current.is_none() {
            self.loss.push(
                "path-no-current-point",
                "a curveto ran without a current point; (0, 0) is used as its start",
            );
            self.current = Some((0.0, 0.0));
            self.subpath_start = Some((0.0, 0.0));
        }
        let (x1, y1) = self.point(c1.0, c1.1);
        let (x2, y2) = self.point(c2.0, c2.1);
        let (x, y) = self.point(end.0, end.1);
        self.path.push(Segment::CubicTo {
            x1,
            y1,
            x2,
            y2,
            x,
            y,
        });
        self.current = Some(end);
    }

    fn close_path(&mut self) {
        self.note_advance();
        if let Some(start) = self.subpath_start {
            if !self.path.is_empty() {
                self.path.push(Segment::Close);
                self.current = Some(start);
            }
        }
    }

    /// Projects one `arc` / `arcn` operator as cubic Bézier segments.
    fn arc_op(&mut self, clockwise: bool, x: f64, y: f64, radius: f64, angle1: f64, angle2: f64) {
        if !x.is_finite()
            || !y.is_finite()
            || !radius.is_finite()
            || radius < 0.0
            || !angle1.is_finite()
            || !angle2.is_finite()
        {
            self.loss.push(
                "operator-malformed",
                "arc has a non-finite or negative operand",
            );
            return;
        }
        let start_angle = angle1.to_radians();
        let mut delta_deg = angle2 - angle1;
        if clockwise {
            while delta_deg > 0.0 {
                delta_deg -= 360.0;
            }
        } else {
            while delta_deg < 0.0 {
                delta_deg += 360.0;
            }
        }
        let start = (
            x + radius * start_angle.cos(),
            y + radius * start_angle.sin(),
        );
        match self.current {
            Some((cx, cy)) if (cx - start.0).abs() > 1e-12 || (cy - start.1).abs() > 1e-12 => {
                self.line_to(start.0, start.1);
            }
            Some(_) => {}
            None => self.move_to(start.0, start.1),
        }
        if delta_deg == 0.0 {
            self.current = Some(start);
            return;
        }
        self.loss.push(
            "arc-approximated",
            "a PostScript arc is approximated by cubic Bézier segments",
        );
        let delta = delta_deg.to_radians();
        let segments = ((delta.abs() / FRAC_PI_2).ceil() as usize).max(1);
        let segment_angle = delta / segments as f64;
        let k = 4.0 / 3.0 * (segment_angle / 4.0).tan();
        for index in 0..segments {
            let t0 = start_angle + segment_angle * index as f64;
            let t1 = t0 + segment_angle;
            let (s0, c0) = t0.sin_cos();
            let (s1, c1) = t1.sin_cos();
            let p0 = (x + radius * c0, y + radius * s0);
            let p3 = (x + radius * c1, y + radius * s1);
            let d0 = (-radius * s0, radius * c0);
            let d1 = (-radius * s1, radius * c1);
            let c1pt = (p0.0 + k * d0.0, p0.1 + k * d0.1);
            let c2pt = (p3.0 - k * d1.0, p3.1 - k * d1.1);
            let (x1, y1) = self.point(c1pt.0, c1pt.1);
            let (x2, y2) = self.point(c2pt.0, c2pt.1);
            let (ox, oy) = self.point(p3.0, p3.1);
            self.path.push(Segment::CubicTo {
                x1,
                y1,
                x2,
                y2,
                x: ox,
                y: oy,
            });
            self.current = Some(p3);
        }
    }

    fn stroke_scale(&mut self) -> f64 {
        let matrix = self.state.ctm;
        let sx = (matrix.m11 * matrix.m11 + matrix.m12 * matrix.m12).sqrt();
        let sy = (matrix.m21 * matrix.m21 + matrix.m22 * matrix.m22).sqrt();
        let scale = sx.max(sy).max(1.0);
        if (sx - sy).abs() > 1e-9 * scale {
            self.loss.push(
                "stroke-width-nonuniform",
                format!(
                    "non-uniform CTM scale ({sx} x {sy}); stroke width uses the geometric mean"
                ),
            );
            (sx * sy).sqrt()
        } else {
            sx
        }
    }

    fn paint_path(&mut self, fill: bool, stroke: bool) {
        if self.path.is_empty() {
            return;
        }
        let mut paint = PathPaint {
            fill: None,
            stroke: None,
            clip: self.state.clip,
            stroke_from_fill: false,
            #[cfg(feature = "gradients")]
            opacity: 1.0,
        };
        if fill {
            paint.fill = Some(Fill::solid(self.state.color));
        }
        if stroke {
            let scale = self.stroke_scale();
            let cap = match self.state.line_cap {
                1 => LineCap::Round,
                2 => LineCap::Square,
                _ => LineCap::Butt,
            };
            let join = match self.state.line_join {
                1 => LineJoin::Round,
                2 => LineJoin::Bevel,
                _ => LineJoin::Miter {
                    limit: self.state.miter_limit,
                },
            };
            let dash = if self.state.dash.is_empty() {
                None
            } else {
                Some(Dash(
                    self.state.dash.iter().map(|value| value * scale).collect(),
                ))
            };
            paint.stroke = Some(Stroke::Solid {
                color: self.state.color,
                width: Width::Scaled(self.state.line_width * scale),
                dash,
                cap: Some(cap),
                join: Some(join),
                #[cfg(feature = "gradients")]
                opacity: 1.0,
            });
        }
        let geometry = PathGeometry {
            segments: self.path.clone(),
            join: CoordJoin::Tuple,
        };
        self.items.push(Item::Draw(Draw {
            paint,
            arrangement: Arrangement::DeferredPath,
            body: DrawBody::Path(PathDraw {
                geometry,
                program: None,
            }),
            ..Draw::default()
        }));
    }

    fn clip_path(&mut self, even_odd: bool) {
        if self.path.is_empty() {
            self.loss.push(
                "operator-malformed",
                "clip with an empty current path has no drawing-model form",
            );
            return;
        }
        if even_odd {
            self.loss.push(
                "clip-fill-rule",
                "an even-odd clip rule is not carried by the drawing model",
            );
        }
        if self.state.clip.is_some() {
            self.loss.push(
                "clip-intersection",
                "a clip intersecting an active clip; the drawing model carries a single clip region",
            );
        }
        let id = self.next_clip;
        self.next_clip += 1;
        self.items.push(Item::DefineClip(ClipDef {
            id,
            shape: ClipShape::Path(PathGeometry {
                segments: self.path.clone(),
                join: CoordJoin::Tuple,
            }),
        }));
        self.state.clip = Some(id);
    }

    fn show(&mut self, bytes: &[u8]) {
        let content = match String::from_utf8(bytes.to_vec()) {
            Ok(text) => text,
            Err(_) => {
                self.loss.push(
                    "text-encoding",
                    "text bytes are not valid UTF-8; decoded lossily",
                );
                String::from_utf8_lossy(bytes).into_owned()
            }
        };
        if let Some(index) = self.text_merge {
            let merged = match self.items.get_mut(index) {
                Some(Item::Draw(draw)) => match &mut draw.body {
                    DrawBody::Text(text) => {
                        text.content.push_str(&content);
                        true
                    }
                    _ => false,
                },
                _ => false,
            };
            if merged {
                self.advance_unknown = true;
                return;
            }
            self.text_merge = None;
        }
        if self.advance_unknown {
            self.loss.push(
                "text-advance",
                "text follows an unpositioned text advance the drawing model does not carry",
            );
        }
        let (ux, uy) = match self.current {
            Some(point) => point,
            None => {
                self.loss.push(
                    "text-no-position",
                    "text is shown without a current point; (0, 0) is used",
                );
                (0.0, 0.0)
            }
        };
        let (face, size) = match &self.state.font {
            Some((name, size)) => (Some(name.clone()), *size),
            None => {
                self.loss
                    .push("text-no-font", "text is shown without a selected font");
                (None, 0.0)
            }
        };
        let (x, y) = self.point(ux, uy);
        let (vx, vy) = apply_linear(&self.state.ctm, 0.0, size);
        let font_height = (vx * vx + vy * vy).sqrt();
        let (dx, dy) = apply_linear(&self.state.ctm, 1.0, 0.0);
        let (ex, ey) = apply_linear(&self.state.ctm, 0.0, 1.0);
        let sx = (dx * dx + dy * dy).sqrt();
        let sy = (ex * ex + ey * ey).sqrt();
        let dot = dx * ex + dy * ey;
        let det = dx * ey - dy * ex;
        let scale = sx.max(sy).max(1.0);
        if (sx - sy).abs() > 1e-6 * scale || dot.abs() > 1e-6 * scale * scale || det < 0.0 {
            self.loss.push(
                "text-transform",
                "a text matrix with shear, non-uniform scaling, or reflection is not carried by the drawing model",
            );
        }
        let angle = (-dy).atan2(dx).to_degrees();
        let rotation = if angle.abs() < 1e-4 {
            None
        } else {
            let rounded = angle.round();
            if (angle - rounded).abs() > 1e-3 {
                self.loss.push(
                    "text-rotation-rounded",
                    format!("text rotation {angle:.4} degrees is rounded to {rounded}"),
                );
            }
            Some(rounded as i32)
        };
        let text = TextDraw {
            x,
            y,
            font_height,
            face,
            color: self.state.color,
            rotation,
            italic: false,
            underline: false,
            strikeout: false,
            weight: 0,
            anchor: TextAnchor::Start,
            baseline: BaselineMode::AtY,
            content,
            native: None,
            font_continuation: false,
            device_run: None,
        };
        let index = self.items.len();
        self.items.push(Item::Draw(Draw {
            paint: PathPaint {
                fill: None,
                stroke: None,
                clip: self.state.clip,
                stroke_from_fill: false,
                #[cfg(feature = "gradients")]
                opacity: 1.0,
            },
            arrangement: Arrangement::RegionFillFirst,
            body: DrawBody::Text(text),
            ..Draw::default()
        }));
        self.text_merge = Some(index);
        self.advance_unknown = true;
    }

    fn operation(&mut self, op: &Op) {
        if !matches!(op, Op::Show { .. }) {
            self.text_merge = None;
        }
        match *op {
            Op::Newpath => {
                self.path.clear();
                self.current = None;
                self.subpath_start = None;
                self.advance_unknown = false;
            }
            Op::Moveto { x, y } => self.move_to(x, y),
            Op::Rmoveto { dx, dy } => {
                let (cx, cy) = self.current_point();
                self.move_to(cx + dx, cy + dy);
            }
            Op::Lineto { x, y } => self.line_to(x, y),
            Op::Rlineto { dx, dy } => {
                let (cx, cy) = self.current_point();
                self.line_to(cx + dx, cy + dy);
            }
            Op::Curveto {
                x1,
                y1,
                x2,
                y2,
                x3,
                y3,
            } => self.curve_to((x1, y1), (x2, y2), (x3, y3)),
            Op::Rcurveto {
                dx1,
                dy1,
                dx2,
                dy2,
                dx3,
                dy3,
            } => {
                let (cx, cy) = self.current_point();
                self.curve_to(
                    (cx + dx1, cy + dy1),
                    (cx + dx2, cy + dy2),
                    (cx + dx3, cy + dy3),
                );
            }
            Op::Arc {
                x,
                y,
                radius,
                angle1,
                angle2,
            } => self.arc_op(false, x, y, radius, angle1, angle2),
            Op::Arcn {
                x,
                y,
                radius,
                angle1,
                angle2,
            } => self.arc_op(true, x, y, radius, angle1, angle2),
            Op::Closepath => self.close_path(),
            Op::Fill => self.paint_path(true, false),
            Op::Stroke => self.paint_path(false, true),
            Op::Eofill => {
                self.loss.push(
                    "fill-rule",
                    "the even-odd fill rule is not carried by the drawing model",
                );
                self.paint_path(true, false);
            }
            Op::Clip => self.clip_path(false),
            Op::Eoclip => self.clip_path(true),
            Op::Setgray { gray } => {
                let channel = unit_to_u8(gray);
                self.state.color = Color::new(channel, channel, channel);
            }
            Op::Setrgbcolor { red, green, blue } => {
                self.state.color = Color::new(unit_to_u8(red), unit_to_u8(green), unit_to_u8(blue));
            }
            Op::Setcmykcolor {
                cyan,
                magenta,
                yellow,
                key,
            } => {
                self.loss.push(
                    "color-space-cmyk",
                    "a DeviceCMYK colour is approximated as sRGB; the colour profile is not carried",
                );
                self.state.color = cmyk_to_color(cyan, magenta, yellow, key);
            }
            Op::Sethsbcolor {
                hue,
                saturation,
                brightness,
            } => {
                self.loss
                    .push("color-space-hsb", "an HSB colour is approximated as sRGB");
                self.state.color = hsb_to_color(hue, saturation, brightness);
            }
            Op::Gsave => self.stack.push(self.state.clone()),
            Op::Grestore => match self.stack.pop() {
                Some(state) => self.state = state,
                None => self.loss.push(
                    "graphics-state-underflow",
                    "grestore without a matching gsave",
                ),
            },
            Op::Setlinewidth { width } => {
                if width.is_finite() && width >= 0.0 {
                    self.state.line_width = width;
                } else {
                    self.loss.push(
                        "operator-malformed",
                        "setlinewidth has a non-finite or negative operand",
                    );
                }
            }
            Op::Setlinecap { code } => {
                if (0..=2).contains(&code) {
                    self.state.line_cap = code as u8;
                } else {
                    self.loss.push(
                        "line-cap",
                        format!("line cap {code} is not a PostScript line cap value"),
                    );
                }
            }
            Op::Setlinejoin { code } => {
                if (0..=2).contains(&code) {
                    self.state.line_join = code as u8;
                } else {
                    self.loss.push(
                        "line-join",
                        format!("line join {code} is not a PostScript line join value"),
                    );
                }
            }
            Op::Setmiterlimit { limit } => {
                if limit.is_finite() && limit >= 1.0 {
                    self.state.miter_limit = limit;
                } else {
                    self.loss.push(
                        "operator-malformed",
                        "setmiterlimit has a non-finite or sub-1 operand",
                    );
                }
            }
            Op::Setdash {
                ref pattern,
                offset,
            } => {
                if offset != 0.0 {
                    self.loss.push(
                        "dash-phase",
                        "a non-zero dash offset is not carried by the drawing model",
                    );
                }
                if pattern
                    .iter()
                    .all(|value| value.is_finite() && *value >= 0.0)
                {
                    self.state.dash = pattern.clone();
                } else {
                    self.loss.push(
                        "operator-malformed",
                        "setdash has a non-finite or negative dash length",
                    );
                }
            }
            Op::Translate { tx, ty } => {
                let matrix = Matrix {
                    m11: 1.0,
                    m12: 0.0,
                    m21: 0.0,
                    m22: 1.0,
                    dx: tx,
                    dy: ty,
                };
                self.state.ctm = mul(&matrix, &self.state.ctm);
            }
            Op::Scale { sx, sy } => {
                let matrix = Matrix {
                    m11: sx,
                    m12: 0.0,
                    m21: 0.0,
                    m22: sy,
                    dx: 0.0,
                    dy: 0.0,
                };
                self.state.ctm = mul(&matrix, &self.state.ctm);
            }
            Op::Rotate { angle } => {
                let radians = angle.to_radians();
                let (sin, cos) = radians.sin_cos();
                let matrix = Matrix {
                    m11: cos,
                    m12: sin,
                    m21: -sin,
                    m22: cos,
                    dx: 0.0,
                    dy: 0.0,
                };
                self.state.ctm = mul(&matrix, &self.state.ctm);
            }
            Op::Concat { matrix } => {
                let matrix = Matrix {
                    m11: matrix[0],
                    m12: matrix[1],
                    m21: matrix[2],
                    m22: matrix[3],
                    dx: matrix[4],
                    dy: matrix[5],
                };
                self.state.ctm = mul(&matrix, &self.state.ctm);
            }
            Op::Findfont { ref name } => {
                self.found_font = Some(name.clone());
                self.scaled_font = None;
            }
            Op::Scalefont { size } => match &self.found_font {
                Some(name) => self.scaled_font = Some((name.clone(), size)),
                None => self
                    .loss
                    .push("font-missing", "scalefont without a preceding findfont"),
            },
            Op::Setfont => {
                if let Some(font) = &self.scaled_font {
                    self.state.font = Some(font.clone());
                } else if let Some(name) = &self.found_font {
                    self.loss.push(
                        "font-missing",
                        "setfont without a scalefont; size 1 is used",
                    );
                    self.state.font = Some((name.clone(), 1.0));
                } else {
                    self.loss
                        .push("font-missing", "setfont without a font on the stack");
                }
            }
            Op::Show { ref text } => self.show(text),
            Op::Unsupported { ref keyword } => {
                self.loss.push(
                    "operator-unsupported",
                    format!("PostScript operator `{keyword}` is not carried by the drawing model"),
                );
            }
            Op::Malformed { ref keyword } => {
                self.loss.push(
                    "operator-malformed",
                    format!("operator {keyword} has unexpected operands"),
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Lowering-side: Drawing display list -> PostScript operator stream.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenKind {
    Group,
    State,
}

struct StrokeSpec {
    color: Color,
    width: f64,
    dash: Option<Vec<f64>>,
    cap: Option<LineCap>,
    join: Option<LineJoin>,
}

struct Lowerer {
    height: f64,
    ops: Vec<Op>,
    loss: LossReport,
    clips: HashMap<u32, ClipShape>,
    clip_used: HashSet<u32>,
    open: Vec<OpenKind>,
}

impl Lowerer {
    fn new(height: f64) -> Self {
        Lowerer {
            height,
            ops: Vec::new(),
            loss: LossReport::faithful(),
            clips: HashMap::new(),
            clip_used: HashSet::new(),
            open: Vec::new(),
        }
    }

    fn emit(&mut self, op: Op) {
        self.ops.push(op);
    }

    fn to_ps(&self, x: f64, y: f64) -> (f64, f64) {
        (x, self.height - y)
    }

    /// `F * T * F` where `F` is the output-space y flip: a transform authored
    /// in output space expressed in PostScript user space.
    fn conjugate(&self, transform: &Matrix) -> Matrix {
        let flip = Matrix {
            m11: 1.0,
            m12: 0.0,
            m21: 0.0,
            m22: -1.0,
            dx: 0.0,
            dy: self.height,
        };
        mul(&flip, &mul(transform, &flip))
    }

    fn emit_concat(&mut self, matrix: &Matrix) {
        self.emit(Op::Concat {
            matrix: [
                matrix.m11, matrix.m12, matrix.m21, matrix.m22, matrix.dx, matrix.dy,
            ],
        });
    }

    fn emit_set_color(&mut self, color: Color) {
        self.emit(Op::Setrgbcolor {
            red: f64::from(color.red) / 255.0,
            green: f64::from(color.green) / 255.0,
            blue: f64::from(color.blue) / 255.0,
        });
    }

    fn emit_geometry(&mut self, geometry: &PathGeometry) {
        let mut current: Option<(f64, f64)> = None;
        let mut start: Option<(f64, f64)> = None;
        for segment in &geometry.segments {
            match *segment {
                Segment::MoveTo { x, y } => {
                    let (px, py) = self.to_ps(x, y);
                    self.emit(Op::Moveto { x: px, y: py });
                    current = Some((x, y));
                    start = Some((x, y));
                }
                Segment::LineTo { x, y } => {
                    let (px, py) = self.to_ps(x, y);
                    self.emit(Op::Lineto { x: px, y: py });
                    current = Some((x, y));
                }
                Segment::CubicTo {
                    x1,
                    y1,
                    x2,
                    y2,
                    x,
                    y,
                } => {
                    let (p1x, p1y) = self.to_ps(x1, y1);
                    let (p2x, p2y) = self.to_ps(x2, y2);
                    let (px, py) = self.to_ps(x, y);
                    self.emit(Op::Curveto {
                        x1: p1x,
                        y1: p1y,
                        x2: p2x,
                        y2: p2y,
                        x3: px,
                        y3: py,
                    });
                    current = Some((x, y));
                }
                Segment::ArcTo {
                    rx,
                    ry,
                    rotation,
                    large,
                    sweep,
                    x,
                    y,
                } => {
                    let from = current.unwrap_or((x, y));
                    let cubics = arc_to_cubics(from, rx, ry, rotation, large, sweep, (x, y));
                    if !cubics.is_empty() {
                        self.loss.push(
                            "arc-approximated",
                            "an elliptical arc segment is emitted as cubic Béziers in PostScript",
                        );
                    }
                    for cubic in cubics {
                        let (p1x, p1y) = self.to_ps(cubic[0].0, cubic[0].1);
                        let (p2x, p2y) = self.to_ps(cubic[1].0, cubic[1].1);
                        let (px, py) = self.to_ps(cubic[2].0, cubic[2].1);
                        self.emit(Op::Curveto {
                            x1: p1x,
                            y1: p1y,
                            x2: p2x,
                            y2: p2y,
                            x3: px,
                            y3: py,
                        });
                    }
                    current = Some((x, y));
                }
                Segment::Close => {
                    self.emit(Op::Closepath);
                    current = start;
                }
            }
        }
    }

    fn emit_rect_clip(&mut self, left: f64, top: f64, right: f64, bottom: f64) {
        let geometry = rect_geometry(left, top, right - left, bottom - top);
        self.emit(Op::Newpath);
        self.emit_geometry(&geometry);
        self.emit(Op::Clip);
    }

    fn emit_clip_shape(&mut self, shape: &ClipShape) {
        let geometry = match shape {
            ClipShape::Bounds(geometry) | ClipShape::Path(geometry) => geometry,
        };
        self.emit(Op::Newpath);
        self.emit_geometry(geometry);
        self.emit(Op::Clip);
    }

    fn open_group(&mut self, transform: &Matrix) {
        let matrix = self.conjugate(transform);
        self.open.push(OpenKind::Group);
        self.emit(Op::Gsave);
        self.emit_concat(&matrix);
    }

    fn close_group(&mut self) {
        match self.open.pop() {
            Some(OpenKind::Group) => self.emit(Op::Grestore),
            Some(OpenKind::State) => {
                self.open.push(OpenKind::State);
                self.loss.push(
                    "group-close-mismatch",
                    "GroupClose found inside an open state push",
                );
            }
            None => self
                .loss
                .push("group-unclosed", "GroupClose without a matching GroupOpen"),
        }
    }

    fn push_state(&mut self) {
        self.open.push(OpenKind::State);
        self.emit(Op::Gsave);
    }

    fn pop_state(&mut self) {
        match self.open.pop() {
            Some(OpenKind::State) => self.emit(Op::Grestore),
            Some(OpenKind::Group) => {
                self.open.push(OpenKind::Group);
                self.loss.push(
                    "state-pop-mismatch",
                    "StatePop found inside an open transform group",
                );
            }
            None => self
                .loss
                .push("state-underflow", "StatePop without a matching StatePush"),
        }
    }

    fn close_open(&mut self) {
        while let Some(kind) = self.open.pop() {
            self.emit(Op::Grestore);
            match kind {
                OpenKind::Group => self
                    .loss
                    .push("group-unclosed", "a transform group was left open"),
                OpenKind::State => self
                    .loss
                    .push("state-unclosed", "a pushed canvas state was left open"),
            }
        }
    }

    fn emit_items(&mut self, items: &[Item]) {
        let mut index = 0;
        while index < items.len() {
            let Some(item) = items.get(index) else {
                break;
            };
            match item {
                Item::GroupOpen { transform } => {
                    self.open_group(transform);
                    index += 1;
                }
                Item::GroupClose => {
                    self.close_group();
                    index += 1;
                }
                Item::StatePush => {
                    self.push_state();
                    index += 1;
                }
                Item::StatePop => {
                    self.pop_state();
                    index += 1;
                }
                Item::DefineClip(def) => {
                    if self.clips.insert(def.id, def.shape.clone()).is_some() {
                        self.loss.push(
                            "clip-redefined",
                            format!("clip id {} was defined more than once", def.id),
                        );
                    }
                    index += 1;
                }
                Item::DefineRasterPattern(_) => {
                    self.loss.push(
                        "raster-pattern-unsupported",
                        "a raster pattern definition is not lowered to PostScript",
                    );
                    index += 1;
                }
                Item::DefineHatchPattern(_) => {
                    self.loss.push(
                        "hatch-pattern-unsupported",
                        "a hatch pattern definition is not lowered to PostScript",
                    );
                    index += 1;
                }
                Item::ClipRectangle(rect) => {
                    self.emit_rect_clip(
                        rect.left as f64,
                        rect.top as f64,
                        rect.right as f64,
                        rect.bottom as f64,
                    );
                    index += 1;
                }
                Item::ClipReset => {
                    self.loss.push(
                        "clip-reset-unsupported",
                        "PostScript cannot reset the clipping path without restoring a saved state",
                    );
                    index += 1;
                }
                Item::ClipFromPath => {
                    self.loss.push(
                        "clip-from-path-unsupported",
                        "ClipFromPath has no current drawing path in the PostScript lowering",
                    );
                    index += 1;
                }
                Item::Draw(draw) => {
                    if let Some(clip_id) = draw.paint.clip {
                        let mut end = index + 1;
                        while end < items.len() {
                            match items.get(end) {
                                Some(Item::Draw(next)) if next.paint.clip == Some(clip_id) => {
                                    end += 1;
                                }
                                _ => break,
                            }
                        }
                        match self.clips.get(&clip_id).cloned() {
                            Some(shape) => {
                                self.clip_used.insert(clip_id);
                                self.push_state();
                                self.emit_clip_shape(&shape);
                                for item in &items[index..end] {
                                    if let Item::Draw(next) = item {
                                        self.emit_draw(next);
                                    }
                                }
                                self.pop_state();
                            }
                            None => {
                                self.loss.push(
                                    "clip-missing",
                                    format!("a drawn run references undefined clip id {clip_id}"),
                                );
                                for item in &items[index..end] {
                                    if let Item::Draw(next) = item {
                                        self.emit_draw(next);
                                    }
                                }
                            }
                        }
                        index = end;
                    } else {
                        self.emit_draw(draw);
                        index += 1;
                    }
                }
            }
        }
        let mut unused: Vec<u32> = self
            .clips
            .keys()
            .copied()
            .filter(|id| !self.clip_used.contains(id))
            .collect();
        unused.sort_unstable();
        for id in unused {
            self.loss.push(
                "clip-unused",
                format!("clip id {id} is never referenced by a drawn run"),
            );
        }
    }

    fn emit_draw(&mut self, draw: &Draw) {
        if draw.provenance.is_some() {
            self.loss.push(
                "run-provenance",
                "a run's carried provenance payload has no PostScript form",
            );
        }
        if draw.device_paint.is_some() {
            self.loss.push(
                "run-device-paint",
                "a run's resolved device paint has no PostScript form",
            );
        }
        if let Some(scale) = draw.scale {
            if scale != 1 {
                self.loss.push(
                    "run-scale",
                    format!("a run's device-unit scale override ({scale}) is not carried"),
                );
            }
        }

        let mut brackets = 0usize;
        if let Some(rect) = draw.clip_bracket {
            self.emit(Op::Gsave);
            self.emit_rect_clip(
                rect.left as f64,
                rect.top as f64,
                rect.right as f64,
                rect.bottom as f64,
            );
            brackets += 1;
        }
        if let Some(transform) = &draw.world_transform {
            let matrix = self.conjugate(transform);
            self.emit(Op::Gsave);
            self.emit_concat(&matrix);
            brackets += 1;
        }
        if let Some(origin) = draw.origin {
            self.emit(Op::Gsave);
            self.emit(Op::Translate {
                tx: origin.x as f64,
                ty: -(origin.y as f64),
            });
            brackets += 1;
        }

        self.emit_draw_body(draw);

        for _ in 0..brackets {
            self.emit(Op::Grestore);
        }
    }

    fn emit_draw_body(&mut self, draw: &Draw) {
        match &draw.body {
            DrawBody::Shape(shape) => {
                let label = match shape.kind {
                    ShapeKind::Rect { .. } => "rectangle",
                    ShapeKind::RoundedRect { .. } => "rounded rectangle",
                    ShapeKind::Ellipse { .. } => "ellipse",
                };
                self.loss.push(
                    "shape-approximated",
                    format!("a {label} shape is emitted as its path in PostScript"),
                );
                let geometry = shape_geometry(&shape.kind);
                self.emit(Op::Newpath);
                self.emit_geometry(&geometry);
                self.emit_paint(&draw.paint);
            }
            DrawBody::Path(path) => {
                if path.geometry.segments.is_empty() {
                    self.loss.push(
                        "empty-path",
                        "a drawn path with no segments has no PostScript form",
                    );
                    return;
                }
                self.emit(Op::Newpath);
                self.emit_geometry(&path.geometry);
                self.emit_paint(&draw.paint);
            }
            DrawBody::Text(text) => {
                if draw.paint.fill.is_some() || draw.paint.stroke.is_some() {
                    self.loss.push(
                        "text-paint",
                        "a text run's paint fields are not carried; TextDraw::color is used",
                    );
                }
                self.emit_text(text);
            }
            DrawBody::Image(_) => self.loss.push(
                "image-unsupported",
                "an embedded image is not lowered to PostScript",
            ),
            DrawBody::BareRect(_) => self.loss.push(
                "bare-rect-unsupported",
                "a bare provenance rectangle is not lowered to PostScript",
            ),
        }
    }

    fn emit_paint(&mut self, paint: &PathPaint) {
        let mut fill_color: Option<Color> = None;
        #[cfg(feature = "gradients")]
        if paint.opacity != ::eikogram::PathPaint::OPAQUE {
            self.loss.push(
                "paint-opacity-unsupported",
                "run opacity is not carried by the PostScript paint operators; the run is painted opaque",
            );
        }
        if let Some(fill) = &paint.fill {
            #[cfg(feature = "gradients")]
            if fill.opacity != ::eikogram::PathPaint::OPAQUE {
                self.loss.push(
                    "paint-opacity-unsupported",
                    "fill opacity is not carried by the PostScript paint operators; the fill is painted opaque",
                );
            }
            match &fill.style {
                FillStyle::None => {}
                FillStyle::Solid { color } => fill_color = Some(*color),
                FillStyle::PatternRef { id } => self.loss.push(
                    "fill-pattern-unsupported",
                    format!("a pattern fill reference ({id}) is not lowered to PostScript"),
                ),
                FillStyle::HatchRef { id } => self.loss.push(
                    "hatch-pattern-unsupported",
                    format!("a hatch fill reference ({id}) is not lowered to PostScript"),
                ),
                #[cfg(feature = "gradients")]
                FillStyle::Gradient(_) => self.loss.push(
                    "gradient-fill-unsupported",
                    "a gradient fill is not lowered to a PostScript shading",
                ),
            }
        }
        let mut stroke_spec: Option<StrokeSpec> = None;
        if let Some(stroke) = &paint.stroke {
            match stroke {
                Stroke::Solid {
                    color,
                    width,
                    dash,
                    cap,
                    join,
                    #[cfg(feature = "gradients")]
                    opacity,
                } => {
                    #[cfg(feature = "gradients")]
                    if *opacity != ::eikogram::PathPaint::OPAQUE {
                        self.loss.push(
                            "paint-opacity-unsupported",
                            "stroke opacity is not carried by the PostScript paint operators; the stroke is painted opaque",
                        );
                    }
                    let width = match width {
                        Width::Scaled(value) => *value,
                        Width::OnePixel | Width::OneLegacy => 1.0,
                        Width::Count(count) => *count as f64,
                        Width::Zero => 0.0,
                    };
                    stroke_spec = Some(StrokeSpec {
                        color: *color,
                        width,
                        dash: dash.as_ref().map(|dash| dash.0.clone()),
                        cap: *cap,
                        join: join.clone(),
                    });
                }
                Stroke::NoneWithZeroWidth => self.loss.push(
                    "stroke-none-with-zero-width",
                    "the doubly-unpainted zero-width stroke quirk is not carried",
                ),
                Stroke::FromFill { color } => {
                    stroke_spec = Some(StrokeSpec {
                        color: *color,
                        width: 1.0,
                        dash: None,
                        cap: None,
                        join: None,
                    });
                }
            }
        }
        if paint.stroke_from_fill && stroke_spec.is_none() {
            if let Some(color) = fill_color {
                stroke_spec = Some(StrokeSpec {
                    color,
                    width: 1.0,
                    dash: None,
                    cap: None,
                    join: None,
                });
            }
        }
        if fill_color.is_some() && stroke_spec.is_some() {
            self.loss.push(
                "paint-split",
                "a run with both fill and stroke lowers to separate fill and stroke operators",
            );
        }
        if fill_color.is_none() && stroke_spec.is_none() {
            self.loss.push(
                "empty-paint",
                "a drawn run with no fill or stroke has no painted PostScript form",
            );
        }
        if let Some(color) = fill_color {
            self.emit_set_color(color);
            self.emit(Op::Fill);
        }
        if let Some(spec) = stroke_spec {
            self.emit_set_color(spec.color);
            self.emit(Op::Setlinewidth { width: spec.width });
            let cap = spec.cap.unwrap_or(LineCap::Butt);
            self.emit(Op::Setlinecap {
                code: match cap {
                    LineCap::Butt => 0,
                    LineCap::Round => 1,
                    LineCap::Square => 2,
                },
            });
            let join = spec.join.clone().unwrap_or(LineJoin::Miter { limit: 10.0 });
            let (code, limit) = match join {
                LineJoin::Miter { limit } => (0, limit),
                LineJoin::Round => (1, 10.0),
                LineJoin::Bevel => (2, 10.0),
            };
            self.emit(Op::Setlinejoin { code });
            self.emit(Op::Setmiterlimit { limit });
            self.emit(Op::Setdash {
                pattern: spec.dash.unwrap_or_default(),
                offset: 0.0,
            });
            self.emit(Op::Stroke);
        }
    }

    fn emit_text(&mut self, text: &TextDraw) {
        if text.italic {
            self.loss.push(
                "text-style",
                "an italic text style is not carried by the PostScript text operators",
            );
        }
        if text.underline {
            self.loss.push(
                "text-style",
                "an underline text style is not carried by the PostScript text operators",
            );
        }
        if text.strikeout {
            self.loss.push(
                "text-style",
                "a strikeout text style is not carried by the PostScript text operators",
            );
        }
        if text.weight != 0 {
            self.loss.push(
                "text-style",
                format!(
                    "text weight {} is not carried by the PostScript text operators",
                    text.weight
                ),
            );
        }
        if text.anchor != TextAnchor::Start {
            self.loss.push(
                "text-anchor",
                "a text anchor other than Start is treated as Start",
            );
        }
        if text.baseline != BaselineMode::AtY {
            self.loss
                .push("text-baseline", "a raised text baseline is treated as AtY");
        }
        if text.native.is_some() {
            self.loss.push(
                "text-native",
                "recovered native font facts are not carried by the PostScript text operators",
            );
        }
        if text.device_run.is_some() {
            self.loss.push(
                "text-device-run",
                "resolved device text facts are not carried by the PostScript text operators",
            );
        }
        if !text.x.is_finite() || !text.y.is_finite() || !text.font_height.is_finite() {
            self.loss
                .push("non-finite", "a text run carries a non-finite number");
            return;
        }
        let face = match &text.face {
            Some(face) if !face.is_empty() => face.clone(),
            _ => {
                self.loss
                    .push("font-defaulted", "a text run without a face uses Helvetica");
                "Helvetica".to_string()
            }
        };
        if text.font_height <= 0.0 {
            self.loss.push(
                "text-font-height",
                "a non-positive font height is not representable as a PostScript font scale",
            );
        }
        self.emit_set_color(text.color);
        self.emit(Op::Findfont { name: face });
        self.emit(Op::Scalefont {
            size: text.font_height,
        });
        self.emit(Op::Setfont);
        let (px, py) = self.to_ps(text.x, text.y);
        let rotation = text.rotation.unwrap_or(0);
        if rotation == 0 {
            self.emit(Op::Moveto { x: px, y: py });
        } else {
            self.emit(Op::Gsave);
            self.emit(Op::Translate { tx: px, ty: py });
            self.emit(Op::Rotate {
                angle: -f64::from(rotation),
            });
            self.emit(Op::Moveto { x: 0.0, y: 0.0 });
        }
        self.emit(Op::Show {
            text: text.content.as_bytes().to_vec(),
        });
        if rotation != 0 {
            self.emit(Op::Grestore);
        }
    }
}

// ---------------------------------------------------------------------------
// Shape and arc geometry helpers.
// ---------------------------------------------------------------------------

fn rect_geometry(x: f64, y: f64, width: f64, height: f64) -> PathGeometry {
    let (x, width) = if width < 0.0 {
        (x + width, -width)
    } else {
        (x, width)
    };
    let (y, height) = if height < 0.0 {
        (y + height, -height)
    } else {
        (y, height)
    };
    let mut geometry = PathGeometry::new(CoordJoin::Tuple);
    geometry.push(Segment::MoveTo { x, y });
    geometry.push(Segment::LineTo { x: x + width, y });
    geometry.push(Segment::LineTo {
        x: x + width,
        y: y + height,
    });
    geometry.push(Segment::LineTo { x, y: y + height });
    geometry.push(Segment::Close);
    geometry
}

fn ellipse_geometry(cx: f64, cy: f64, rx: f64, ry: f64) -> PathGeometry {
    let k = 0.552_284_749_830_793_6;
    let mut geometry = PathGeometry::new(CoordJoin::Tuple);
    geometry.push(Segment::MoveTo { x: cx + rx, y: cy });
    geometry.push(Segment::CubicTo {
        x1: cx + rx,
        y1: cy + k * ry,
        x2: cx + k * rx,
        y2: cy + ry,
        x: cx,
        y: cy + ry,
    });
    geometry.push(Segment::CubicTo {
        x1: cx - k * rx,
        y1: cy + ry,
        x2: cx - rx,
        y2: cy + k * ry,
        x: cx - rx,
        y: cy,
    });
    geometry.push(Segment::CubicTo {
        x1: cx - rx,
        y1: cy - k * ry,
        x2: cx - k * rx,
        y2: cy - ry,
        x: cx,
        y: cy - ry,
    });
    geometry.push(Segment::CubicTo {
        x1: cx + k * rx,
        y1: cy - ry,
        x2: cx + rx,
        y2: cy - k * ry,
        x: cx + rx,
        y: cy,
    });
    geometry.push(Segment::Close);
    geometry
}

fn rounded_rect_geometry(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    rx: f64,
    ry: f64,
) -> PathGeometry {
    let k = 0.552_284_749_830_793_6;
    let rx = rx.abs().min(width.abs() / 2.0);
    let ry = ry.abs().min(height.abs() / 2.0);
    let mut geometry = PathGeometry::new(CoordJoin::Tuple);
    geometry.push(Segment::MoveTo { x: x + rx, y });
    geometry.push(Segment::LineTo {
        x: x + width - rx,
        y,
    });
    geometry.push(Segment::CubicTo {
        x1: x + width - rx + k * rx,
        y1: y,
        x2: x + width,
        y2: y + ry - k * ry,
        x: x + width,
        y: y + ry,
    });
    geometry.push(Segment::LineTo {
        x: x + width,
        y: y + height - ry,
    });
    geometry.push(Segment::CubicTo {
        x1: x + width,
        y1: y + height - ry + k * ry,
        x2: x + width - rx + k * rx,
        y2: y + height,
        x: x + width - rx,
        y: y + height,
    });
    geometry.push(Segment::LineTo {
        x: x + rx,
        y: y + height,
    });
    geometry.push(Segment::CubicTo {
        x1: x + rx - k * rx,
        y1: y + height,
        x2: x,
        y2: y + height - ry + k * ry,
        x,
        y: y + height - ry,
    });
    geometry.push(Segment::LineTo { x, y: y + ry });
    geometry.push(Segment::CubicTo {
        x1: x,
        y1: y + ry - k * ry,
        x2: x + rx - k * rx,
        y2: y,
        x: x + rx,
        y,
    });
    geometry.push(Segment::Close);
    geometry
}

fn shape_geometry(kind: &ShapeKind) -> PathGeometry {
    match *kind {
        ShapeKind::Rect {
            x,
            y,
            width,
            height,
        } => rect_geometry(x, y, width, height),
        ShapeKind::RoundedRect {
            x,
            y,
            width,
            height,
            rx,
            ry,
        } => rounded_rect_geometry(x, y, width, height, rx, ry),
        ShapeKind::Ellipse { cx, cy, rx, ry } => ellipse_geometry(cx, cy, rx, ry),
    }
}

/// Approximate an elliptical arc (SVG endpoint parameterisation) with cubic
/// Bézier segments. Returns triples of (control1, control2, endpoint).
fn arc_to_cubics(
    from: (f64, f64),
    rx: f64,
    ry: f64,
    rotation_degrees: f64,
    large: bool,
    sweep: bool,
    to: (f64, f64),
) -> Vec<[(f64, f64); 3]> {
    if from == to {
        return Vec::new();
    }
    let mut rx = rx.abs();
    let mut ry = ry.abs();
    if rx == 0.0 || ry == 0.0 {
        return vec![[from, to, to]];
    }
    let phi = rotation_degrees.to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();
    let dx = (from.0 - to.0) / 2.0;
    let dy = (from.1 - to.1) / 2.0;
    let x1p = cos_phi * dx + sin_phi * dy;
    let y1p = -sin_phi * dx + cos_phi * dy;
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let scale = lambda.sqrt();
        rx *= scale;
        ry *= scale;
    }
    let numerator = (rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p).max(0.0);
    let denominator = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let coefficient = if denominator == 0.0 {
        0.0
    } else {
        (if large == sweep { -1.0 } else { 1.0 }) * (numerator / denominator).sqrt()
    };
    let cxp = coefficient * (rx * y1p / ry);
    let cyp = coefficient * (-ry * x1p / rx);
    let cx = cos_phi * cxp - sin_phi * cyp + (from.0 + to.0) / 2.0;
    let cy = sin_phi * cxp + cos_phi * cyp + (from.1 + to.1) / 2.0;

    fn vector_angle(ux: f64, uy: f64, vx: f64, vy: f64) -> f64 {
        let dot = ux * vx + uy * vy;
        let length = (ux * ux + uy * uy).sqrt() * (vx * vx + vy * vy).sqrt();
        if length == 0.0 {
            return 0.0;
        }
        let angle = (dot / length).clamp(-1.0, 1.0).acos();
        if ux * vy - uy * vx < 0.0 {
            -angle
        } else {
            angle
        }
    }

    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = vector_angle(1.0, 0.0, ux, uy);
    let mut delta = vector_angle(ux, uy, vx, vy);
    if !sweep && delta > 0.0 {
        delta -= TAU;
    } else if sweep && delta < 0.0 {
        delta += TAU;
    }
    let segments = (delta.abs() / FRAC_PI_2).ceil().max(1.0) as usize;
    let segment_angle = delta / segments as f64;
    let alpha = 4.0 / 3.0 * (segment_angle / 4.0).tan();

    let point = |angle: f64| -> (f64, f64) {
        let (sin_t, cos_t) = angle.sin_cos();
        let x = cx + rx * cos_t * cos_phi - ry * sin_t * sin_phi;
        let y = cy + rx * cos_t * sin_phi + ry * sin_t * cos_phi;
        (x, y)
    };
    let derivative = |angle: f64| -> (f64, f64) {
        let (sin_t, cos_t) = angle.sin_cos();
        let x = -rx * sin_t * cos_phi - ry * cos_t * sin_phi;
        let y = -rx * sin_t * sin_phi + ry * cos_t * cos_phi;
        (x, y)
    };

    let mut cubics = Vec::with_capacity(segments);
    for index in 0..segments {
        let start = theta1 + segment_angle * index as f64;
        let end = start + segment_angle;
        let (p0x, p0y) = point(start);
        let (p1x, p1y) = point(end);
        let (d0x, d0y) = derivative(start);
        let (d1x, d1y) = derivative(end);
        cubics.push([
            (p0x + alpha * d0x, p0y + alpha * d0y),
            (p1x - alpha * d1x, p1y - alpha * d1y),
            (p1x, p1y),
        ]);
    }
    cubics
}
