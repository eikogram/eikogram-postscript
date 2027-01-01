//! End-to-end EPS conversion through the `read` feature: the upstream craft-ps
//! fixture, the per-conversion limits and the loud drawing loss report.

#![cfg(feature = "read")]

use eikogram_ps::read::{bounding_box, eps_to_pdf, is_eps, Limits};

/// The upstream craft-ps fixture: a plotter drawing with arcs, lines, colours
/// and text in a substitute font.
const IMG_EPS: &[u8] = include_bytes!("fixtures/upstream/eps2svg/img.eps");

fn eps(body: &str) -> Vec<u8> {
    format!("%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 10 20 110 70\n%%EndComments\n{body}\n%%EOF\n")
        .into_bytes()
}

/// The Flate-decoded page content stream (object 4) of a converted PDF.
fn page_content(pdf: &[u8]) -> String {
    let at = pdf
        .windows(7)
        .position(|w| w == b"4 0 obj")
        .expect("content object");
    let rest = &pdf[at..];
    let s = rest
        .windows(6)
        .position(|w| w == b"stream")
        .expect("stream")
        + 6;
    let s = s + if rest[s] == b'\r' { 2 } else { 1 };
    let e = rest
        .windows(9)
        .position(|w| w == b"endstream")
        .expect("endstream");
    let inflated = miniz_oxide::inflate::decompress_to_vec_zlib(&rest[s..e])
        .or_else(|_| miniz_oxide::inflate::decompress_to_vec_zlib(&rest[s..e - 1]))
        .expect("the content stream is Flate data");
    String::from_utf8_lossy(&inflated).into_owned()
}

#[test]
fn the_upstream_eps_fixture_converts_to_a_one_page_pdf() {
    assert!(is_eps(IMG_EPS));
    assert_eq!(bounding_box(IMG_EPS), Some([36.0, 36.0, 576.0, 756.0]));
    let converted = eps_to_pdf(IMG_EPS, Limits::default()).expect("the fixture converts");
    assert_eq!(converted.bbox, [36.0, 36.0, 576.0, 756.0]);
    assert!(converted.steps > 0 && converted.steps <= Limits::default().steps);
    assert!(converted.memory > 0 && converted.memory <= Limits::default().memory);
    let pdf = String::from_utf8_lossy(&converted.pdf);
    assert!(
        pdf.starts_with("%PDF-1.5\n"),
        "{}",
        &pdf[..pdf.len().min(60)]
    );
    assert!(
        pdf.contains("/MediaBox [0 0 540 720]"),
        "{}",
        &pdf[..pdf.len().min(2000)]
    );
    // The bounding box's corner moves to the page origin.
    let content = page_content(&converted.pdf);
    assert!(content.starts_with("1 0 0 1 -36 -36 cm"), "{content}");
    // The fixture's green arc sets its stroke colour as DeviceRGB.
    assert!(content.contains("0 1 0 RG"), "{content}");
    assert!(content.contains("S"), "{content}");
    assert!(converted.warnings.is_empty(), "{:?}", converted.warnings);
}

#[test]
fn an_endless_program_stops_at_the_step_limit() {
    let program = eps("{ 1 } loop");
    let error = eps_to_pdf(
        &program,
        Limits {
            steps: 10_000,
            ..Limits::default()
        },
    )
    .expect_err("the loop hits the step limit");
    assert!(error.contains("runs too long"), "{error}");
    let kept = eps_to_pdf(
        &program,
        Limits {
            steps: 10_000,
            keep_unpainted: true,
            ..Limits::default()
        },
    )
    .expect("keep_unpainted returns a blank page");
    assert!(
        kept.warnings
            .iter()
            .any(|w| w == "the program runs too long"),
        "{:?}",
        kept.warnings
    );
    assert!(
        kept.steps <= 10_001,
        "the step limit stopped it: {}",
        kept.steps
    );
}

#[test]
fn a_huge_string_stops_at_the_memory_limit() {
    // 5 MB is charged in about 312,000 steps (well inside the default), then fails the 1 MiB cap.
    let program = eps("5000000 string pop");
    assert_eq!(
        eps_to_pdf(
            &program,
            Limits {
                memory: 1 << 20,
                ..Limits::default()
            }
        )
        .unwrap_err(),
        "out of memory"
    );
    let kept = eps_to_pdf(
        &program,
        Limits {
            memory: 1 << 20,
            keep_unpainted: true,
            ..Limits::default()
        },
    )
    .expect("keep_unpainted returns a blank page");
    assert!(
        kept.warnings.iter().any(|w| w == "out of memory"),
        "{:?}",
        kept.warnings
    );
    assert_eq!(
        page_content(&kept.pdf)
            .lines()
            .filter(|line| *line == "f")
            .count(),
        0
    );
}

#[test]
fn hostile_programs_end_with_an_error_not_a_hang_or_panic() {
    let limits = Limits {
        steps: 200_000,
        memory: 64 << 20,
        ..Limits::default()
    };
    for body in [
        "{ } loop",
        "/f { f } def f",
        "/f { 1 f } def f",
        "{ 1 } loop",
        "1000000000 array",
        "0 1 1e9 { pop } for",
        "/x 10 dict def x begin x begin",
        "100000 { gsave } repeat",
        "{ { { { { { stop } exec } exec } exec } exec } exec } loop",
        "(unterminated",
        "1 0 idiv",
        "currentfile 100000000 string readstring",
        "/A85 currentfile /ASCII85Decode filter def ~>",
        "0 0 moveto 1 1 1e300 1e300 0 0 curveto stroke",
        "[1e300 0 0 1e300 0 0] concat 0 0 1 1 rectfill",
    ] {
        // Each program ends by an error or the limits, never by hanging or panicking.
        let _ = eps_to_pdf(&eps(body), limits);
    }
    // Nothing painted and an error: no PDF, so the caller keeps the preview.
    assert!(eps_to_pdf(&eps("1 0 div"), limits).is_err());
    assert!(
        eps_to_pdf(b"%!PS-Adobe-3.0 EPSF-3.0\n0 0 1 1 rectfill\n", limits).is_err(),
        "no bounding box"
    );
    assert!(eps_to_pdf(b"not postscript", limits).is_err());
    assert_eq!(
        eps_to_pdf(&eps("/n /m cvx def /m /n cvx def n"), Limits::default()).unwrap_err(),
        "executable name resolution limit"
    );
}

#[test]
fn a_blank_page_keeps_a_warning_when_execution_fails_after_painting() {
    let converted = eps_to_pdf(
        &eps("10 20 5 5 rectfill nonexistentoperator"),
        Limits::default(),
    )
    .expect("what was painted before the error is kept");
    assert!(
        converted.warnings.iter().any(|w| w.contains("undefined")),
        "{:?}",
        converted.warnings
    );
    assert!(
        page_content(&converted.pdf).contains("f"),
        "the rectangle is painted"
    );
}

#[cfg(feature = "drawing")]
#[test]
fn eps_to_drawing_returns_a_drawing_with_a_loud_loss_report() {
    use eikogram_ps::read::eps_to_drawing;

    let fixture = eps_to_drawing(IMG_EPS, Limits::default()).expect("the fixture projects");
    assert_eq!(fixture.drawing.canvas.width, 540.0);
    assert_eq!(fixture.drawing.canvas.height, 720.0);
    assert!(
        fixture.drawing.items.len() >= 30,
        "{}",
        fixture.drawing.items.len()
    );
    assert!(
        !fixture.loss.is_faithful(),
        "the text spans' marked content is reported"
    );

    let cmyk = eps_to_drawing(
        &eps("1 0 0 0 setcmykcolor 10 20 50 30 rectfill"),
        Limits::default(),
    )
    .expect("the page projects");
    assert!(cmyk
        .loss
        .entries()
        .iter()
        .any(|entry| entry.code == "color-space-cmyk"));
}
