//! The eikogram projection: `eikogram-postscript` implements
//! `eikogram::ToDrawing` / `FromDrawing` in its `eikogram` module, with a
//! `LossReport` for everything the drawing model cannot carry. These tests
//! drive the traits over PostScript fixtures and the lowered drawings.

use eikogram::{
    Arrangement, BaselineMode, Canvas, Color, CoordJoin, Dash, Draw, DrawBody, Drawing, Fill,
    FillStyle, FromDrawing, ImageArrangement, ImageDraw, Item, LineCap, LineJoin, LossReport,
    PathDraw, PathGeometry, PathPaint, Preamble, Raster, RasterFormat, Segment, ShapeDraw,
    ShapeKind, Stroke, TextAnchor, TextDraw, ToDrawing, Width,
};
use eikogram_postscript::{
    document_to_drawing, drawing_to_document, drawing_to_postscript, postscript_to_drawing,
    Document, Page,
};

fn close(left: f64, right: f64) -> bool {
    (left - right).abs() < 1e-6
}

fn loss_codes(report: &LossReport) -> Vec<&str> {
    report
        .entries()
        .iter()
        .map(|entry| entry.code.as_str())
        .collect()
}

fn draw_of(drawing: &Drawing, index: usize) -> &Draw {
    match drawing.items.get(index) {
        Some(Item::Draw(draw)) => draw,
        other => panic!("item {index} is not a draw: {other:?}"),
    }
}

fn test_canvas(width: f64, height: f64) -> Canvas {
    Canvas {
        width,
        height,
        preamble: Preamble { tx: 0.0, ty: 0.0 },
        degenerate_y_repair: false,
        alias_namespace: false,
        scale: 1,
    }
}

fn polygon_path(points: &[(f64, f64)]) -> PathGeometry {
    let mut geometry = PathGeometry::new(CoordJoin::Tuple);
    for (index, (x, y)) in points.iter().enumerate() {
        if index == 0 {
            geometry.push(Segment::MoveTo { x: *x, y: *y });
        } else {
            geometry.push(Segment::LineTo { x: *x, y: *y });
        }
    }
    geometry.push(Segment::Close);
    geometry
}

fn fill_draw(points: &[(f64, f64)], color: Color) -> Draw {
    Draw {
        paint: PathPaint {
            fill: Some(Fill::solid(color)),
            stroke: None,
            clip: None,
            stroke_from_fill: false,
            #[cfg(feature = "gradients")]
            opacity: 1.0,
        },
        arrangement: Arrangement::DeferredPath,
        body: DrawBody::Path(PathDraw {
            geometry: polygon_path(points),
            program: None,
        }),
        ..Draw::default()
    }
}

// ---------------------------------------------------------------------------
// PostScript -> Drawing.
// ---------------------------------------------------------------------------

#[test]
fn a_filled_rectangle_path_projects_to_resolved_geometry() {
    let source = concat!(
        "%!PS-Adobe-3.0 EPSF-3.0\n",
        "%%BoundingBox: 0 0 100 100\n",
        "1 0 0 setrgbcolor\n",
        "newpath\n",
        "10 20 moveto\n",
        "40 20 lineto\n",
        "40 50 lineto\n",
        "10 50 lineto\n",
        "closepath\n",
        "fill\n",
        "showpage\n",
    );
    let projected = postscript_to_drawing(source).expect("the fixture projects");
    assert!(projected.loss.is_faithful(), "{}", projected.loss);
    let drawing = &projected.drawing;
    assert_eq!(drawing.canvas.width, 100.0);
    assert_eq!(drawing.canvas.height, 100.0);
    assert_eq!(drawing.canvas.preamble, Preamble { tx: 0.0, ty: 0.0 });
    assert_eq!(drawing.canvas.scale, 1);
    assert_eq!(drawing.items.len(), 1);
    let draw = draw_of(drawing, 0);
    assert_eq!(draw.arrangement, Arrangement::DeferredPath);
    assert_eq!(draw.paint.fill, Some(Fill::solid(Color::new(255, 0, 0))));
    assert!(draw.paint.stroke.is_none());
    let DrawBody::Path(path) = &draw.body else {
        panic!("expected a path draw: {:?}", draw.body);
    };
    assert_eq!(path.geometry.join, CoordJoin::Tuple);
    match &path.geometry.segments[..] {
        [Segment::MoveTo { x: x0, y: y0 }, Segment::LineTo { x: x1, y: y1 }, Segment::LineTo { x: x2, y: y2 }, Segment::LineTo { x: x3, y: y3 }, Segment::Close] =>
        {
            assert!(close(*x0, 10.0) && close(*y0, 80.0));
            assert!(close(*x1, 40.0) && close(*y1, 80.0));
            assert!(close(*x2, 40.0) && close(*y2, 50.0));
            assert!(close(*x3, 10.0) && close(*y3, 50.0));
        }
        other => panic!("unexpected segments: {other:?}"),
    }
}

#[test]
fn a_stroked_polyline_carries_width_colour_and_line_state() {
    let source = concat!(
        "%!PS-Adobe-3.0\n",
        "%%BoundingBox: 0 0 200 100\n",
        "0.2 0.4 0.6 setrgbcolor\n",
        "3 setlinewidth\n",
        "1 setlinecap\n",
        "2 setlinejoin\n",
        "newpath 10 10 moveto 50 10 lineto 50 40 lineto stroke\n",
        "showpage\n",
    );
    let projected = postscript_to_drawing(source).expect("the fixture projects");
    assert!(projected.loss.is_faithful(), "{}", projected.loss);
    let draw = draw_of(&projected.drawing, 0);
    assert_eq!(draw.arrangement, Arrangement::DeferredPath);
    assert!(draw.paint.fill.is_none());
    let Some(Stroke::Solid {
        color,
        width,
        dash,
        cap,
        join,
        ..
    }) = &draw.paint.stroke
    else {
        panic!("expected a solid stroke: {:?}", draw.paint.stroke);
    };
    assert_eq!(*color, Color::new(51, 102, 153));
    assert!(matches!(width, Width::Scaled(value) if close(*value, 3.0)));
    assert!(dash.is_none());
    assert_eq!(*cap, Some(LineCap::Round));
    assert_eq!(*join, Some(LineJoin::Bevel));
    let DrawBody::Path(path) = &draw.body else {
        panic!("expected a path draw");
    };
    match &path.geometry.segments[..] {
        [Segment::MoveTo { x: x0, y: y0 }, Segment::LineTo { x: x1, y: y1 }, Segment::LineTo { x: x2, y: y2 }] =>
        {
            assert!(close(*x0, 10.0) && close(*y0, 90.0));
            assert!(close(*x1, 50.0) && close(*y1, 90.0));
            assert!(close(*x2, 50.0) && close(*y2, 60.0));
        }
        other => panic!("unexpected segments: {other:?}"),
    }
}

#[test]
fn gray_dash_and_miter_limit_project_into_the_stroke() {
    let source = concat!(
        "%!PS-Adobe-3.0\n",
        "%%BoundingBox: 0 0 100 100\n",
        "0.5 setgray\n",
        "2 setlinewidth 0 setlinejoin 4 setmiterlimit\n",
        "[5 3] 0 setdash\n",
        "newpath 0 0 moveto 10 10 lineto stroke\n",
        "showpage\n",
    );
    let projected = postscript_to_drawing(source).expect("the fixture projects");
    assert!(projected.loss.is_faithful(), "{}", projected.loss);
    let draw = draw_of(&projected.drawing, 0);
    let Some(Stroke::Solid {
        color,
        width,
        dash,
        cap,
        join,
        ..
    }) = &draw.paint.stroke
    else {
        panic!("expected a solid stroke");
    };
    assert_eq!(*color, Color::new(128, 128, 128));
    assert!(matches!(width, Width::Scaled(value) if close(*value, 2.0)));
    assert_eq!(*dash, Some(Dash(vec![5.0, 3.0])));
    assert_eq!(*cap, Some(LineCap::Butt));
    assert_eq!(*join, Some(LineJoin::Miter { limit: 4.0 }));
}

#[test]
fn translate_scale_and_gstate_are_flattened() {
    let source = concat!(
        "%!PS-Adobe-3.0\n",
        "%%BoundingBox: 0 0 100 100\n",
        "gsave\n",
        "50 50 translate\n",
        "2 2 scale\n",
        "0.5 setgray\n",
        "newpath 0 0 moveto 10 0 lineto 10 10 lineto closepath fill\n",
        "grestore\n",
        "newpath 0 0 moveto 100 0 lineto stroke\n",
        "showpage\n",
    );
    let projected = postscript_to_drawing(source).expect("the fixture projects");
    assert!(projected.loss.is_faithful(), "{}", projected.loss);
    assert_eq!(projected.drawing.items.len(), 2);
    let first = draw_of(&projected.drawing, 0);
    assert_eq!(
        first.paint.fill,
        Some(Fill::solid(Color::new(128, 128, 128)))
    );
    assert!(first.paint.stroke.is_none());
    let DrawBody::Path(path) = &first.body else {
        panic!("expected a path draw");
    };
    match &path.geometry.segments[..] {
        [Segment::MoveTo { x: x0, y: y0 }, Segment::LineTo { x: x1, y: y1 }, Segment::LineTo { x: x2, y: y2 }, Segment::Close] =>
        {
            assert!(close(*x0, 50.0) && close(*y0, 50.0));
            assert!(close(*x1, 70.0) && close(*y1, 50.0));
            assert!(close(*x2, 70.0) && close(*y2, 30.0));
        }
        other => panic!("unexpected segments: {other:?}"),
    }
    // The grestore restored the colour and line state.
    let second = draw_of(&projected.drawing, 1);
    assert!(second.paint.fill.is_none());
    let Some(Stroke::Solid {
        color,
        width,
        dash,
        cap,
        join,
        ..
    }) = &second.paint.stroke
    else {
        panic!("expected a solid stroke");
    };
    assert_eq!(*color, Color::black());
    assert!(matches!(width, Width::Scaled(value) if close(*value, 1.0)));
    assert!(dash.is_none());
    assert_eq!(*cap, Some(LineCap::Butt));
    assert_eq!(*join, Some(LineJoin::Miter { limit: 10.0 }));
    let DrawBody::Path(path) = &second.body else {
        panic!("expected a path draw");
    };
    match &path.geometry.segments[..] {
        [Segment::MoveTo { x: x0, y: y0 }, Segment::LineTo { x: x1, y: y1 }] => {
            assert!(close(*x0, 0.0) && close(*y0, 100.0));
            assert!(close(*x1, 100.0) && close(*y1, 100.0));
        }
        other => panic!("unexpected segments: {other:?}"),
    }
}

#[test]
fn concat_and_rotate_compose_into_output_coordinates() {
    let source = concat!(
        "%!PS-Adobe-3.0\n",
        "%%BoundingBox: 0 0 200 200\n",
        "[0.5 0 0 0.5 10 20] concat\n",
        "newpath 10 0 moveto 30 0 lineto stroke\n",
        "showpage\n",
    );
    let projected = postscript_to_drawing(source).expect("the fixture projects");
    assert!(projected.loss.is_faithful(), "{}", projected.loss);
    let draw = draw_of(&projected.drawing, 0);
    let DrawBody::Path(path) = &draw.body else {
        panic!("expected a path draw");
    };
    match &path.geometry.segments[..] {
        [Segment::MoveTo { x: x0, y: y0 }, Segment::LineTo { x: x1, y: y1 }] => {
            assert!(close(*x0, 15.0) && close(*y0, 180.0));
            assert!(close(*x1, 25.0) && close(*y1, 180.0));
        }
        other => panic!("unexpected segments: {other:?}"),
    }

    let rotated = concat!(
        "%!PS-Adobe-3.0\n",
        "%%BoundingBox: 0 0 200 200\n",
        "90 rotate\n",
        "newpath 0 0 moveto 10 0 lineto stroke\n",
        "showpage\n",
    );
    let projected = postscript_to_drawing(rotated).expect("the rotated fixture projects");
    assert!(projected.loss.is_faithful(), "{}", projected.loss);
    let draw = draw_of(&projected.drawing, 0);
    let DrawBody::Path(path) = &draw.body else {
        panic!("expected a path draw");
    };
    match &path.geometry.segments[..] {
        [Segment::MoveTo { x: x0, y: y0 }, Segment::LineTo { x: x1, y: y1 }] => {
            assert!(close(*x0, 0.0) && close(*y0, 200.0));
            assert!(close(*x1, 0.0) && close(*y1, 190.0));
        }
        other => panic!("unexpected segments: {other:?}"),
    }
}

#[test]
fn a_text_sequence_projects_to_a_resolved_text_run() {
    let source = concat!(
        "%!PS-Adobe-3.0\n",
        "%%BoundingBox: 0 0 200 200\n",
        "/Helvetica findfont 12 scalefont setfont\n",
        "10 50 moveto (Hello) show\n",
        "showpage\n",
    );
    let projected = postscript_to_drawing(source).expect("the fixture projects");
    assert!(projected.loss.is_faithful(), "{}", projected.loss);
    let draw = draw_of(&projected.drawing, 0);
    let DrawBody::Text(text) = &draw.body else {
        panic!("expected a text draw: {:?}", draw.body);
    };
    assert!(close(text.x, 10.0));
    assert!(close(text.y, 150.0));
    assert!(close(text.font_height, 12.0));
    assert_eq!(text.face.as_deref(), Some("Helvetica"));
    assert_eq!(text.color, Color::black());
    assert_eq!(text.rotation, None);
    assert_eq!(text.anchor, TextAnchor::Start);
    assert_eq!(text.baseline, BaselineMode::AtY);
    assert_eq!(text.content, "Hello");
    assert!(!text.italic && !text.underline && !text.strikeout);
    assert_eq!(text.weight, 0);
}

#[test]
fn the_family_text_sequence_under_the_document_flip_projects_faithfully() {
    // The exact shape the SVG -> PS writer emits: the document-level y flip
    // plus the text run's own local flip.
    let source = concat!(
        "%!PS-Adobe-3.0\n",
        "%%BoundingBox: 0 0 200 100\n",
        "0 100 translate 1 -1 scale\n",
        "/Helvetica findfont 12 scalefont setfont\n",
        "10 50 translate 1 -1 scale 0 0 moveto (Hello) show\n",
        "showpage\n",
    );
    let projected = postscript_to_drawing(source).expect("the fixture projects");
    assert!(projected.loss.is_faithful(), "{}", projected.loss);
    let draw = draw_of(&projected.drawing, 0);
    let DrawBody::Text(text) = &draw.body else {
        panic!("expected a text draw");
    };
    assert!(close(text.x, 10.0));
    assert!(close(text.y, 50.0));
    assert!(close(text.font_height, 12.0));
    assert_eq!(text.face.as_deref(), Some("Helvetica"));
    assert_eq!(text.rotation, None);
    assert_eq!(text.content, "Hello");
}

#[test]
fn unsupported_operators_are_reported_loudly() {
    let source = concat!(
        "%!PS-Adobe-3.0\n",
        "%%BoundingBox: 0 0 100 100\n",
        "/sq { newpath 0 0 moveto 10 0 lineto 10 10 lineto closepath fill } def\n",
        "sq\n",
        "0.1 0.2 0.3 0.4 setcmykcolor\n",
        "0 0 100 100 shfill\n",
        "newpath 0 0 moveto 10 10 lineto 0 10 lineto closepath eofill\n",
        "showpage\n",
    );
    let projected = postscript_to_drawing(source).expect("the partial projection succeeds");
    assert!(!projected.loss.is_faithful());
    let codes = loss_codes(&projected.loss);
    assert!(codes.contains(&"operator-unsupported"), "{codes:?}");
    assert!(codes.contains(&"color-space-cmyk"), "{codes:?}");
    assert!(codes.contains(&"fill-rule"), "{codes:?}");
    let details: Vec<&str> = projected
        .loss
        .entries()
        .iter()
        .map(|entry| entry.detail.as_str())
        .collect();
    assert!(details.iter().any(|detail| detail.contains("def")));
    assert!(details.iter().any(|detail| detail.contains("shfill")));

    // The trait is faithful-or-loud: a lossy projection answers Err.
    let document = Document::parse(source).expect("parses");
    let error = document.to_drawing().expect_err("the projection is lossy");
    assert!(!error.is_faithful());
}

#[test]
fn malformed_operands_and_state_underflow_are_reported() {
    let source = concat!(
        "%!PS-Adobe-3.0\n",
        "%%BoundingBox: 0 0 100 100\n",
        "1 moveto\n",
        "grestore\n",
        "0.5 setdash 0 0 1 0\n",
        "showpage\n",
    );
    let projected = postscript_to_drawing(source).expect("the partial projection succeeds");
    let codes = loss_codes(&projected.loss);
    assert!(codes.contains(&"operator-malformed"), "{codes:?}");
    assert!(codes.contains(&"graphics-state-underflow"), "{codes:?}");
}

#[test]
fn array_and_dictionary_operators_can_use_marks_across_procedure_boundaries() {
    for prefix in [
        "/endarr { ] } def",
        "/begarr { [ } def",
        "/enddict { >> } def",
        "/begdict { << } def",
        "mark 1 2 ] pop",
        "mark /a 1 >> pop",
        "[ { ] } ] pop",
    ] {
        assert_projects_stroke(prefix);
    }
}

#[test]
fn missing_marks_are_operand_errors_during_projection() {
    for source in ["]", ">>"] {
        let projected = postscript_to_drawing(source).expect("operator names parse");
        assert!(loss_codes(&projected.loss).contains(&"operator-malformed"));
    }
}

#[test]
fn pdfmark_consumes_an_open_mark_without_swallowing_the_drawing() {
    for prolog in [
        "",
        "/pdfmark where {pop} {userdict /pdfmark /cleartomark load put} ifelse\n",
    ] {
        assert_projects_stroke(&format!("%!PS\n{prolog}[ /Title (Doc) /DOCINFO pdfmark"));
    }
}

fn assert_projects_stroke(prefix: &str) {
    let source = format!("{prefix}\nnewpath 0 0 moveto 10 10 lineto stroke showpage");
    let document = Document::parse(&source).expect("valid PostScript");
    assert_eq!(document.pages.len(), 1, "{source:?}");
    let projected = postscript_to_drawing(&source).expect("the page projects");
    assert_eq!(projected.drawing.items.len(), 1, "{source:?}");
    assert!(draw_of(&projected.drawing, 0).paint.stroke.is_some());
}

#[test]
fn unbalanced_procedure_braces_report_only_a_parse_loss() {
    for source in [
        "%!PS\n}",
        "%!PS\n/draw { showpage",
        "[ } ]",
        "<< } >>",
        "[1 { ]",
        "<< /x { 1 >>",
        "showpage { [ } ] }",
    ] {
        let error = postscript_to_drawing(source).expect_err("unbalanced braces");
        assert_eq!(loss_codes(&error), ["parse"], "{source:?}");
    }
}

#[test]
fn balanced_pageless_programs_still_report_no_pages() {
    for source in [
        "",
        "%!PS\n% } ] >>\n",
        "{ << /x [1 { showpage } (]) ] >> }",
        "{ ] } { [ } { >> } { << }",
        "mark 1 2 ] mark /a 1 >>",
        "<< /x true /y [false null] >>",
        "[1",
        "<< /x 1",
    ] {
        let document = Document::parse(source).expect("balanced program");
        assert!(document.pages.is_empty());
        let error = postscript_to_drawing(source).expect_err("no pages");
        assert_eq!(loss_codes(&error), ["no-pages"], "{source:?}");
    }
}

#[test]
fn page_level_losses_are_reported() {
    // No bounding box: the default Letter page is used and reported.
    let no_bbox = postscript_to_drawing("newpath 0 0 moveto 10 10 lineto stroke\n")
        .expect("the fixture projects");
    let codes = loss_codes(&no_bbox.loss);
    assert!(codes.contains(&"page-bbox-defaulted"), "{codes:?}");
    assert_eq!(no_bbox.drawing.canvas.width, 612.0);
    assert_eq!(no_bbox.drawing.canvas.height, 792.0);

    // Two pages: only the first is projected, loudly.
    let multi = concat!(
        "%!PS-Adobe-3.0\n",
        "%%BoundingBox: 0 0 100 100\n",
        "showpage\n",
        "showpage\n",
    );
    let projected = postscript_to_drawing(multi).expect("the fixture projects");
    assert!(loss_codes(&projected.loss).contains(&"page-multiple"));

    // No page at all is a refusal.
    let document = Document::parse("%!PS-Adobe-3.0\n").expect("parses");
    let error = document_to_drawing(&document).expect_err("no pages");
    assert_eq!(logical_error_code(&error), "no-pages");

    // A lex error surfaces as the parse loss.
    let error = postscript_to_drawing(")").expect_err("the source does not lex");
    assert_eq!(logical_error_code(&error), "parse");
}

fn logical_error_code(report: &LossReport) -> &str {
    report
        .entries()
        .first()
        .map(|entry| entry.code.as_str())
        .unwrap_or("")
}

// ---------------------------------------------------------------------------
// Drawing -> PostScript -> Drawing.
// ---------------------------------------------------------------------------

#[test]
fn a_faithful_drawing_round_trips_through_postscript() {
    let drawing = Drawing {
        canvas: test_canvas(100.0, 100.0),
        items: vec![
            Item::Draw(fill_draw(
                &[(10.0, 20.0), (40.0, 20.0), (40.0, 50.0), (10.0, 50.0)],
                Color::new(255, 0, 0),
            )),
            Item::Draw(Draw {
                paint: PathPaint {
                    fill: None,
                    stroke: Some(Stroke::Solid {
                        color: Color::new(0, 0, 255),
                        width: Width::Scaled(2.5),
                        dash: Some(Dash(vec![4.0, 2.0])),
                        cap: Some(LineCap::Round),
                        join: Some(LineJoin::Miter { limit: 4.0 }),
                        #[cfg(feature = "gradients")]
                        opacity: 1.0,
                    }),
                    clip: None,
                    stroke_from_fill: false,
                    #[cfg(feature = "gradients")]
                    opacity: 1.0,
                },
                arrangement: Arrangement::DeferredPath,
                body: DrawBody::Path(PathDraw {
                    geometry: polygon_path(&[(0.0, 0.0), (100.0, 50.0)]),
                    program: None,
                }),
                ..Draw::default()
            }),
        ],
    };
    let lowered = drawing_to_document(&drawing).expect("the drawing lowers");
    assert!(lowered.loss.is_faithful(), "{}", lowered.loss);
    let source = lowered.document.to_source();
    let text = String::from_utf8(source).expect("source is UTF-8");
    let projected = postscript_to_drawing(&text).expect("the lowered source projects");
    assert!(projected.loss.is_faithful(), "{}", projected.loss);
    assert_eq!(projected.drawing, drawing);

    // The faithful-or-loud trait path agrees.
    let document = Document::from_drawing(&drawing).expect("faithful from_drawing");
    let source = drawing_to_postscript(&drawing).expect("faithful drawing_to_postscript");
    assert_eq!(document.to_source(), source);
    let from_bytes = Document::parse(&text).expect("parses");
    assert_eq!(from_bytes.to_drawing().expect("faithful"), drawing);
}

#[test]
fn a_parsed_faithful_drawing_canonicalizes_and_round_trips() {
    let source = concat!(
        "%!PS-Adobe-3.0\n",
        "%%BoundingBox: 0 0 100 100\n",
        "gsave\n",
        "10 20 translate\n",
        "2 2 scale\n",
        "0.5 setgray\n",
        "newpath 0 0 moveto 10 0 lineto 10 10 lineto closepath fill\n",
        "grestore\n",
        "0.2 0.4 0.6 setrgbcolor\n",
        "2 setlinewidth 1 setlinecap 0 setlinejoin\n",
        "newpath 0 0 moveto 100 0 lineto stroke\n",
        "/Helvetica findfont 10 scalefont setfont\n",
        "5 5 moveto (Hi) show\n",
        "showpage\n",
    );
    let first = postscript_to_drawing(source).expect("the fixture projects");
    assert!(first.loss.is_faithful(), "{}", first.loss);
    let lowered = drawing_to_document(&first.drawing).expect("lowering succeeds");
    assert!(lowered.loss.is_faithful(), "{}", lowered.loss);
    let text = String::from_utf8(lowered.document.to_source()).expect("UTF-8");
    let second = postscript_to_drawing(&text).expect("the lowered source projects");
    assert!(second.loss.is_faithful(), "{}", second.loss);
    assert_eq!(second.drawing, first.drawing);
}

#[test]
fn a_clip_path_round_trips_through_postscript() {
    let source = concat!(
        "%!PS-Adobe-3.0\n",
        "%%BoundingBox: 0 0 100 100\n",
        "gsave\n",
        "newpath 0 0 moveto 50 0 lineto 50 50 lineto 0 50 lineto closepath clip\n",
        "1 0 0 setrgbcolor\n",
        "newpath 0 0 moveto 100 0 lineto 100 100 lineto closepath fill\n",
        "grestore\n",
        "newpath 0 0 moveto 10 10 lineto stroke\n",
        "showpage\n",
    );
    let projected = postscript_to_drawing(source).expect("the fixture projects");
    assert!(projected.loss.is_faithful(), "{}", projected.loss);
    let drawing = projected.drawing;
    assert_eq!(drawing.items.len(), 3);
    assert!(matches!(drawing.items[0], Item::DefineClip(_)));
    let first = draw_of(&drawing, 1);
    assert_eq!(first.paint.clip, Some(0));
    let second = draw_of(&drawing, 2);
    assert!(second.paint.clip.is_none());

    let lowered = drawing_to_document(&drawing).expect("the clipped drawing lowers");
    assert!(lowered.loss.is_faithful(), "{}", lowered.loss);
    let text = String::from_utf8(lowered.document.to_source()).expect("UTF-8");
    let reparsed = postscript_to_drawing(&text).expect("the lowered source projects");
    assert!(reparsed.loss.is_faithful(), "{}", reparsed.loss);
    assert_eq!(reparsed.drawing, drawing);
}

#[test]
fn a_group_transform_flattens_into_output_geometry() {
    let mut drawing = Drawing {
        canvas: test_canvas(100.0, 100.0),
        items: vec![
            Item::GroupOpen {
                transform: eikogram::Matrix {
                    m11: 1.0,
                    m12: 0.0,
                    m21: 0.0,
                    m22: 1.0,
                    dx: 10.0,
                    dy: 20.0,
                },
            },
            Item::Draw(fill_draw(
                &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)],
                Color::new(255, 0, 0),
            )),
            Item::GroupClose,
        ],
    };
    let lowered = drawing_to_document(&drawing).expect("the grouped drawing lowers");
    assert!(lowered.loss.is_faithful(), "{}", lowered.loss);
    let text = String::from_utf8(lowered.document.to_source()).expect("UTF-8");
    let projected = postscript_to_drawing(&text).expect("the lowered source projects");
    assert!(projected.loss.is_faithful(), "{}", projected.loss);
    // The re-projected drawing is flat: the transform is baked into the
    // geometry (translated by (10, 20) in output space).
    drawing.items = vec![Item::Draw(fill_draw(
        &[(10.0, 20.0), (20.0, 20.0), (20.0, 30.0)],
        Color::new(255, 0, 0),
    ))];
    assert_eq!(projected.drawing, drawing);
}

#[test]
fn every_colour_channel_round_trips_through_postscript() {
    let mut items = Vec::new();
    for value in 0..=255_u16 {
        let channel = value as u8;
        items.push(Item::Draw(fill_draw(
            &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)],
            Color::new(
                channel,
                255 - channel,
                (channel.wrapping_mul(3)).wrapping_add(7),
            ),
        )));
    }
    let drawing = Drawing {
        canvas: test_canvas(100.0, 100.0),
        items,
    };
    let lowered = drawing_to_document(&drawing).expect("the drawing lowers");
    assert!(lowered.loss.is_faithful(), "{}", lowered.loss);
    let text = String::from_utf8(lowered.document.to_source()).expect("UTF-8");
    let projected = postscript_to_drawing(&text).expect("the lowered source projects");
    assert!(projected.loss.is_faithful(), "{}", projected.loss);
    assert_eq!(projected.drawing, drawing);
}

#[test]
fn a_text_run_round_trips_through_postscript() {
    let drawing = Drawing {
        canvas: test_canvas(200.0, 100.0),
        items: vec![Item::Draw(Draw {
            paint: PathPaint::default(),
            arrangement: Arrangement::RegionFillFirst,
            body: DrawBody::Text(TextDraw {
                x: 12.0,
                y: 34.0,
                font_height: 11.0,
                face: Some("Helvetica".to_string()),
                color: Color::new(0, 64, 192),
                rotation: None,
                italic: false,
                underline: false,
                strikeout: false,
                weight: 0,
                anchor: TextAnchor::Start,
                baseline: BaselineMode::AtY,
                content: "Hello, world".to_string(),
                native: None,
                font_continuation: false,
                device_run: None,
            }),
            ..Draw::default()
        })],
    };
    let lowered = drawing_to_document(&drawing).expect("the text drawing lowers");
    assert!(lowered.loss.is_faithful(), "{}", lowered.loss);
    let text = String::from_utf8(lowered.document.to_source()).expect("UTF-8");
    let projected = postscript_to_drawing(&text).expect("the lowered source projects");
    assert!(projected.loss.is_faithful(), "{}", projected.loss);
    assert_eq!(projected.drawing, drawing);
}

#[test]
fn a_rotated_text_run_round_trips_through_postscript() {
    let drawing = Drawing {
        canvas: test_canvas(200.0, 100.0),
        items: vec![Item::Draw(Draw {
            paint: PathPaint::default(),
            arrangement: Arrangement::RegionFillFirst,
            body: DrawBody::Text(TextDraw {
                x: 40.0,
                y: 20.0,
                font_height: 9.0,
                face: Some("Times-Roman".to_string()),
                color: Color::black(),
                rotation: Some(30),
                italic: false,
                underline: false,
                strikeout: false,
                weight: 0,
                anchor: TextAnchor::Start,
                baseline: BaselineMode::AtY,
                content: "Tilted".to_string(),
                native: None,
                font_continuation: false,
                device_run: None,
            }),
            ..Draw::default()
        })],
    };
    let lowered = drawing_to_document(&drawing).expect("the rotated text drawing lowers");
    assert!(lowered.loss.is_faithful(), "{}", lowered.loss);
    let text = String::from_utf8(lowered.document.to_source()).expect("UTF-8");
    let projected = postscript_to_drawing(&text).expect("the lowered source projects");
    assert!(projected.loss.is_faithful(), "{}", projected.loss);
    assert_eq!(projected.drawing, drawing);
}

#[test]
fn from_drawing_reports_what_postscript_cannot_express() {
    let drawing = Drawing {
        canvas: test_canvas(100.0, 100.0),
        items: vec![
            Item::Draw(Draw {
                paint: PathPaint::default(),
                arrangement: Arrangement::RegionFillFirst,
                body: DrawBody::Shape(ShapeDraw {
                    kind: ShapeKind::Ellipse {
                        cx: 50.0,
                        cy: 50.0,
                        rx: 10.0,
                        ry: 5.0,
                    },
                }),
                ..Draw::default()
            }),
            Item::Draw(Draw {
                paint: PathPaint::default(),
                arrangement: Arrangement::RegionFillFirst,
                body: DrawBody::Image(ImageDraw {
                    raster: Raster {
                        format: RasterFormat::Png,
                        payload: vec![1, 2, 3],
                    },
                    arrangement: ImageArrangement::Placed {
                        x: 0.0,
                        y: 0.0,
                        width: 10.0,
                        height: 10.0,
                    },
                }),
                ..Draw::default()
            }),
            Item::Draw(Draw {
                paint: PathPaint {
                    fill: Some(Fill {
                        style: FillStyle::Solid {
                            color: Color::black(),
                        },
                        #[cfg(feature = "gradients")]
                        opacity: 1.0,
                    }),
                    stroke: Some(Stroke::Solid {
                        color: Color::white(),
                        width: Width::Scaled(1.0),
                        dash: None,
                        cap: Some(LineCap::Butt),
                        join: Some(LineJoin::Miter { limit: 10.0 }),
                        #[cfg(feature = "gradients")]
                        opacity: 1.0,
                    }),
                    clip: None,
                    stroke_from_fill: false,
                    #[cfg(feature = "gradients")]
                    opacity: 1.0,
                },
                arrangement: Arrangement::DeferredPath,
                body: DrawBody::Path(PathDraw {
                    geometry: polygon_path(&[(0.0, 0.0), (10.0, 0.0)]),
                    program: None,
                }),
                ..Draw::default()
            }),
            Item::Draw(Draw {
                paint: PathPaint::default(),
                arrangement: Arrangement::RegionFillFirst,
                body: DrawBody::Text(TextDraw {
                    x: 5.0,
                    y: 5.0,
                    font_height: 10.0,
                    face: None,
                    color: Color::black(),
                    rotation: None,
                    italic: false,
                    underline: true,
                    strikeout: false,
                    weight: 0,
                    anchor: TextAnchor::Middle,
                    baseline: BaselineMode::AtY,
                    content: "x".to_string(),
                    native: None,
                    font_continuation: false,
                    device_run: None,
                }),
                ..Draw::default()
            }),
        ],
    };
    let lowered = drawing_to_document(&drawing).expect("lowering produces a partial document");
    let codes = loss_codes(&lowered.loss);
    assert!(codes.contains(&"shape-approximated"), "{codes:?}");
    assert!(codes.contains(&"image-unsupported"), "{codes:?}");
    assert!(codes.contains(&"paint-split"), "{codes:?}");
    assert!(codes.contains(&"text-style"), "{codes:?}");
    assert!(codes.contains(&"text-anchor"), "{codes:?}");
    assert!(codes.contains(&"font-defaulted"), "{codes:?}");

    // The trait refuses the lossy lowering.
    let error = Document::from_drawing(&drawing).expect_err("the lowering is lossy");
    assert!(loss_codes(&error).contains(&"image-unsupported"));
    assert!(drawing_to_postscript(&drawing).is_err());
}

#[cfg(feature = "gradients")]
#[test]
fn a_gradient_fill_answers_gradient_fill_unsupported() {
    let gradient = eikogram::Gradient::linear(
        eikogram::GradientPoint::new(0.0, 0.0),
        eikogram::GradientPoint::new(1.0, 0.0),
        vec![
            eikogram::GradientStop::opaque(0.0, Color::new(255, 0, 0)),
            eikogram::GradientStop::opaque(1.0, Color::new(0, 0, 255)),
        ],
    );
    let drawing = Drawing {
        canvas: test_canvas(100.0, 100.0),
        items: vec![Item::Draw(Draw {
            paint: PathPaint {
                fill: Some(Fill::gradient(gradient)),
                ..PathPaint::default()
            },
            arrangement: Arrangement::DeferredPath,
            body: DrawBody::Path(PathDraw {
                geometry: polygon_path(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]),
                program: None,
            }),
            ..Draw::default()
        })],
    };
    let lowered = drawing_to_document(&drawing).expect("lowering produces a partial document");
    let codes = loss_codes(&lowered.loss);
    assert!(codes.contains(&"gradient-fill-unsupported"), "{codes:?}");
}

#[cfg(feature = "gradients")]
#[test]
fn paint_opacity_is_reported_as_unsupported() {
    let drawing = Drawing {
        canvas: test_canvas(100.0, 100.0),
        items: vec![Item::Draw(Draw {
            paint: PathPaint {
                fill: Some(Fill::solid(Color::new(1, 2, 3)).with_opacity(0.5)),
                stroke: Some(Stroke::Solid {
                    color: Color::new(0, 0, 0),
                    width: Width::Scaled(1.0),
                    dash: None,
                    cap: None,
                    join: None,
                    opacity: 0.25,
                }),
                clip: None,
                stroke_from_fill: false,
                opacity: 0.5,
            },
            arrangement: Arrangement::DeferredPath,
            body: DrawBody::Path(PathDraw {
                geometry: polygon_path(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]),
                program: None,
            }),
            ..Draw::default()
        })],
    };
    let lowered = drawing_to_document(&drawing).expect("lowering produces a partial document");
    let count = lowered
        .loss
        .entries()
        .iter()
        .filter(|entry| entry.code == "paint-opacity-unsupported")
        .count();
    assert_eq!(count, 3, "{}", lowered.loss);
}

#[test]
fn an_empty_drawing_round_trips_through_postscript() {
    let drawing = Drawing {
        canvas: test_canvas(32.0, 24.0),
        items: Vec::new(),
    };
    let lowered = drawing_to_document(&drawing).expect("the empty drawing lowers");
    assert!(lowered.loss.is_faithful(), "{}", lowered.loss);
    let text = String::from_utf8(lowered.document.to_source()).expect("UTF-8");
    let projected = postscript_to_drawing(&text).expect("the lowered source projects");
    assert!(projected.loss.is_faithful(), "{}", projected.loss);
    assert_eq!(projected.drawing, drawing);
}

#[test]
fn page_projection_selects_a_page() {
    let document = Document::parse(concat!(
        "%!PS-Adobe-3.0\n",
        "%%BoundingBox: 0 0 100 100\n",
        "1 0 0 setrgbcolor newpath 0 0 moveto 10 0 lineto 10 10 lineto fill\n",
        "showpage\n",
        "0 0 1 setrgbcolor newpath 5 5 moveto 15 5 lineto 15 15 lineto fill\n",
        "showpage\n",
    ))
    .expect("parses");
    let first = eikogram_postscript::page_to_drawing(&document, 0).expect("page 0 projects");
    let second = eikogram_postscript::page_to_drawing(&document, 1).expect("page 1 projects");
    assert_eq!(
        draw_of(&first.drawing, 0).paint.fill,
        Some(Fill::solid(Color::new(255, 0, 0)))
    );
    assert_eq!(
        draw_of(&second.drawing, 0).paint.fill,
        Some(Fill::solid(Color::new(0, 0, 255)))
    );
    assert!(eikogram_postscript::page_to_drawing(&document, 2).is_err());
    assert!(!document.pages.is_empty());
    assert!(document
        .pages
        .iter()
        .all(|page: &Page| !page.ops.is_empty()));
}
