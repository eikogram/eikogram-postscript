//! Additional hostile-input, limit and boundary tests for the EPS/AI container layer.
//!
//! The upstream craft-eps tests live in [`super::tests`], [`super::ai_lex`],
//! [`super::ai_stream`], [`super::ascii85`], [`super::embedded`] and
//! [`super::postscript`]; these tests cover boundaries and integrations added by this port:
//! sniff window edges, exact header and EPSI limits, zero-sized limits, the DSC header bridge
//! and [`crate::Document::parse_eps`].

use super::*;
use crate::{Document, TokenKind};

fn dos(ps: &[u8], metafile: &[u8], tiff: &[u8]) -> Vec<u8> {
    let mut out = DOS_MAGIC.to_vec();
    let metafile_at = DOS_HEADER + ps.len();
    let at = |start: usize, part: &[u8]| if part.is_empty() { 0 } else { start };
    for v in [
        DOS_HEADER,
        ps.len(),
        at(metafile_at, metafile),
        metafile.len(),
        at(metafile_at + metafile.len(), tiff),
        tiff.len(),
    ] {
        out.extend((v as u32).to_le_bytes());
    }
    out.extend([0xFF, 0xFF]);
    for part in [ps, metafile, tiff] {
        out.extend_from_slice(part);
    }
    out
}

#[test]
fn sniff_pdf_private_data_at_the_window_edges() {
    let scan_key = |key: &[u8], start: usize, total: usize| {
        let mut bytes = vec![b' '; total];
        bytes[..9].copy_from_slice(b"%PDF-1.5\n");
        bytes[start..start + key.len()].copy_from_slice(key);
        sniff(&bytes).expect("a PDF").illustrator
    };
    let total = MAX_PDF_SCAN * 3;
    for key in [&b"/AIPrivateData"[..], b"/AIPDFPrivateData"] {
        // The whole key inside the first window, ending at its final byte.
        assert!(scan_key(key, MAX_PDF_SCAN - key.len(), total));
        // One byte later: the key straddles the end of the first window and is far from the end.
        assert!(!scan_key(key, MAX_PDF_SCAN - key.len() + 1, total));
        // The whole key inside the last window, starting at its first byte.
        assert!(scan_key(key, total - MAX_PDF_SCAN, total));
        // One byte earlier: the key straddles the start of the last window.
        assert!(!scan_key(key, total - MAX_PDF_SCAN - 1, total));
    }
}

#[test]
fn sniff_edges_and_binary_eps_illustrator() {
    assert_eq!(sniff(b""), None);
    assert_eq!(sniff(b"%"), None);
    assert_eq!(
        sniff(b"%!"),
        Some(Sniffed {
            kind: Kind::PostScript,
            illustrator: false
        })
    );
    let epsf_at_end = sniff(b"%!PS-Adobe-3.0 EPSF");
    assert_eq!(epsf_at_end.map(|s| s.kind), Some(Kind::Eps));
    // `EPSF` after the first line's line end does not make the file encapsulated.
    assert_eq!(
        sniff(b"%!PS-Adobe-3.0\nEPSF").map(|s| s.kind),
        Some(Kind::PostScript)
    );
    assert_eq!(
        sniff(b"%!PS-Adobe-3.0\rEPSF").map(|s| s.kind),
        Some(Kind::PostScript)
    );
    // A bare DOS magic is still an EPS file whose header cannot be read.
    assert_eq!(
        sniff(&DOS_MAGIC),
        Some(Sniffed {
            kind: Kind::Eps,
            illustrator: false
        })
    );
    assert!(!is_eps(b"%PDF-1.5\n"));
    assert!(!is_eps(b"%!PS-Adobe-3.0\n"));
    let illustrator = b"%!PS-Adobe-3.0 EPSF-3.0\n%%Creator: Adobe Illustrator(R) 8.0\n";
    let file = wrap(illustrator, Some(b"TIFF"), None).expect("wraps");
    assert_eq!(
        sniff(&file),
        Some(Sniffed {
            kind: Kind::Eps,
            illustrator: true
        })
    );
    assert!(is_eps(&file));
}

#[test]
fn comments_header_limit_boundaries_and_defensive_boxes() {
    let line = "%%BoundingBox: 1 2 3 4\n";
    let ps_at = |prefix: usize| {
        let mut bytes = vec![b'\n'; prefix];
        bytes.extend_from_slice(line.as_bytes());
        bytes
    };
    // The first MAX_HEADER bytes hold the full fourth number.
    let inside = MAX_HEADER - line.len() + 1;
    assert_eq!(
        Comments::read(&ps_at(inside)).bounding_box,
        Some([1.0, 2.0, 3.0, 4.0])
    );
    // One byte later the fourth number is cut off by the header window.
    assert_eq!(Comments::read(&ps_at(inside + 1)).bounding_box, None);
    // A caller-selected limit bounds the scan, and zero reads nothing.
    let wide = format!(
        "%!PS-Adobe-3.0\n{}%%BoundingBox: 1 2 3 4\n",
        "%%DocumentFonts: Helvetica\n".repeat(100)
    );
    assert_eq!(
        Comments::read(wide.as_bytes()).bounding_box,
        Some([1.0, 2.0, 3.0, 4.0])
    );
    assert_eq!(
        Comments::read_with_header_limit(wide.as_bytes(), 20).bounding_box,
        None
    );
    assert_eq!(
        Comments::read_with_header_limit(wide.as_bytes(), 0),
        Comments::default()
    );
    assert_eq!(
        Comments::read_with_header_limit(b"", 0),
        Comments::default()
    );
    // Malformed or zero-area boxes are refused, never a panic.
    for value in [
        "NaN 0 1 1",
        "0 0 NaN 1",
        "0 0 1 NaN",
        "0 0 inf 1",
        "0 0 1 -inf",
        "1 1 1 2",
        "1 1 2 1",
        "0 0",
        "0 0 1",
        "0 0 1 1 2",
        "0 0 1 1 trailing",
    ] {
        let source = format!("%!PS-Adobe-3.0\n%%BoundingBox: {value}\n");
        assert_eq!(
            Comments::read(source.as_bytes()).bounding_box,
            None,
            "box {value:?}"
        );
    }
}

#[test]
fn comments_deferred_box_skips_nested_trailer_blocks() {
    let nested_only = "%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: (atend)\n%%EndComments\nnewpath\n%%Trailer\n%%BeginData: 18\n%%BoundingBox: 0 0 5 5\n%%EndData\n%%EOF\n";
    assert_eq!(Comments::read(nested_only.as_bytes()).bounding_box, None);
    // An unmatched `%%EndData` opens a nesting level that the box before it stays inside.
    let unbalanced = "%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: (atend)\n%%EndComments\n%%Trailer\n%%BoundingBox: 0 0 5 5\n%%EndData\n%%EOF\n";
    assert_eq!(Comments::read(unbalanced.as_bytes()).bounding_box, None);
    // The outer box after the nested block is found.
    let outer = "%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: (atend)\n%%EndComments\n%%BeginData: 24\n%%BoundingBox: 0 0 5 5\n%%EndData\n%%Trailer\n%%BoundingBox: 1 2 30 40\n%%EOF\n";
    assert_eq!(
        Comments::read(outer.as_bytes()).bounding_box,
        Some([1.0, 2.0, 30.0, 40.0])
    );
}

#[test]
fn epsi_accepts_the_largest_side_and_refuses_partial_samples() {
    let mut ps = format!("%%BeginPreview: {MAX_EPSI} 1 1 1\n").into_bytes();
    let zeros = "0".repeat(MAX_EPSI / 4);
    for chunk in zeros.as_bytes().chunks(64) {
        ps.push(b'%');
        ps.extend_from_slice(chunk);
        ps.push(b'\n');
    }
    ps.extend_from_slice(b"%%EndPreview\n");
    let bitmap = epsi(&ps).expect("largest accepted side");
    assert_eq!((bitmap.width, bitmap.height), (MAX_EPSI as u32, 1));
    assert_eq!(bitmap.gray.len(), MAX_EPSI);
    assert!(bitmap.gray.iter().all(|value| *value == 255));
    // The largest size claimed with no samples is refused without allocating its bitmap.
    assert_eq!(
        epsi(format!("%%BeginPreview: {MAX_EPSI} {MAX_EPSI} 8 1\n%00\n%%EndPreview\n").as_bytes()),
        None
    );
    // A half byte of samples is missing a sample.
    assert_eq!(epsi(b"%%BeginPreview: 1 1 8 1\n%0\n%%EndPreview\n"), None);
    // Extra nibbles after the needed bytes do not change the first sample.
    let one = epsi(b"%%BeginPreview: 1 1 8 1\n%00F\n%%EndPreview\n").expect("one sample");
    assert_eq!(one.gray, [255]);
}

#[test]
fn ascii85_zero_and_boundary_limits() {
    assert_eq!(ascii85::decode(b"", 0), None);
    assert_eq!(ascii85::decode(b"~>", 0), Some(vec![]));
    assert_eq!(ascii85::decode(b" \n\t~>", 0), Some(vec![]));
    assert_eq!(ascii85::decode(b"z~>", 3), None);
    assert_eq!(ascii85::decode(b"z~>", 4), Some(vec![0; 4]));
    assert_eq!(ascii85::decode(b"z z~>", 7), None);
    assert_eq!(ascii85::decode(b"z z~>", 8), Some(vec![0; 8]));
    assert_eq!(ascii85::end_of_data(b""), None);
    assert_eq!(ascii85::end_of_data(b"~ >"), Some(3));
    assert_eq!(ascii85::end_of_data(b"~\n\t >"), Some(5));
    // The decoder gives no bytes for a zero limit and reports an oversized `z` as an error.
    use std::io::Read;
    let mut decoder = ascii85::Decoder::new(&b"~>"[..], 0);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).expect("empty data");
    assert!(out.is_empty());
    assert!(decoder.into_inner().is_empty());
    let mut decoder = ascii85::Decoder::new(&b"z~>"[..], 3);
    let mut out = Vec::new();
    assert!(decoder.read_to_end(&mut out).is_err());
}

#[test]
fn rectangles_cover_colours_aliases_saves_and_hostile_inputs() {
    assert_eq!(simple_rectangles(b""), None);
    assert_eq!(simple_rectangles(b"not postscript"), None);
    assert_eq!(simple_rectangles(b"\xff\xfe"), None);
    assert_eq!(simple_rectangles(b"1 0 0 setrgbcolor newpath clip"), None);
    assert_eq!(simple_rectangles(b"1e999 0 1 1 rectfill"), None);
    assert_eq!(simple_rectangles(b"1 0 0 setrgbcolor 0 0 rectfill"), None);
    let rects =
        simple_rectangles(b"1 0 0 setrgbcolor 10 20 30 40 rectfill\n").expect("one rectangle");
    assert_eq!(
        rects,
        vec![Rectangle {
            x: 10.0,
            y: 20.0,
            width: 30.0,
            height: 40.0,
            color: [255, 0, 0, 255],
        }]
    );
    let rects = simple_rectangles(b"30 50 -10 -20 rectfill").expect("normalized");
    assert_eq!(
        (rects[0].x, rects[0].y, rects[0].width, rects[0].height),
        (20.0, 30.0, 10.0, 20.0)
    );
    let rects = simple_rectangles(
        b"/R { rectfill } def 1 0 0 setrgbcolor gsave 0 0 1 setrgbcolor 0 0 1 1 rectfill grestore 2 2 3 3 rectfill",
    )
    .expect("alias and restore");
    assert_eq!(rects.len(), 2);
    assert_eq!(rects[0].color, [0, 0, 255, 255]);
    assert_eq!(rects[1].color, [255, 0, 0, 255]);
    // The save depth is bounded, and exactly the limit is accepted.
    let at_limit = format!(
        "{}0 0 1 1 rectfill",
        "gsave ".repeat(MAX_SIMPLE_RECTANGLE_SAVE_DEPTH)
    );
    assert!(simple_rectangles(at_limit.as_bytes()).is_some());
    let over_limit = format!(
        "{}0 0 1 1 rectfill",
        "gsave ".repeat(MAX_SIMPLE_RECTANGLE_SAVE_DEPTH + 1)
    );
    assert_eq!(simple_rectangles(over_limit.as_bytes()), None);
}

#[test]
fn ai_lex_and_stream_boundaries() {
    assert_eq!(ai_lex::number(b""), None);
    assert_eq!(ai_lex::number(b"nan"), None);
    assert_eq!(ai_lex::number(b"inf"), None);
    assert_eq!(ai_lex::number(b"1e999"), None);
    assert_eq!(ai_lex::number(b"+.5"), Some(0.5));
    let negative_zero = ai_lex::number(b"-0").expect("a number");
    assert!(negative_zero == 0.0 && negative_zero.is_sign_negative());
    let mut lexer = ai_lex::Lexer::new(b"");
    assert_eq!(lexer.next_token(), None);
    assert_eq!(lexer.offset(), 0);
    assert_eq!(lexer.rest(), b"");
    lexer.seek(usize::MAX);
    assert_eq!(lexer.offset(), 0);
    let mut lexer = ai_lex::Lexer::new(b"abc ");
    assert_eq!(lexer.skip_past(b"~>"), b"abc ");
    assert_eq!(lexer.offset(), 4);
    assert_eq!(lexer.next_token(), None);
    assert_eq!(lexer.slice(10, 20), b"");
    // A zero limit refuses a token without reading it; an empty stream still ends cleanly.
    assert_eq!(
        ai_stream::Lexer::with_limit(&b""[..], 0)
            .next_token()
            .expect("empty"),
        None
    );
    assert!(matches!(
        ai_stream::Lexer::with_limit(&b"x"[..], 0).next_token(),
        Err(ai_stream::Error::TooLarge { limit: 0 })
    ));
    let mut lexer = ai_stream::Lexer::with_limit(&b"xy"[..], 1);
    assert!(matches!(
        lexer.next_token(),
        Err(ai_stream::Error::TooLarge { limit: 1 })
    ));
    assert!(
        matches!(lexer.next_token(), Ok(None)),
        "a refused token stays refused"
    );
    let tokens: Vec<_> = ai_stream::Lexer::with_limit(&b"x"[..], 1)
        .collect::<Result<Vec<_>, _>>()
        .expect("one byte token at the limit");
    assert_eq!(
        tokens,
        vec![ai_stream::Token {
            tok: ai_stream::Tok::Word(b"x".to_vec()),
            hidden: false,
        }]
    );
}

#[test]
fn postscript_scanner_boundaries_terminate() {
    let mut scanner = postscript::Scanner::new(b"abc", 99);
    assert_eq!(scanner.pos, 3);
    assert_eq!(scanner.token(), None);
    // Nesting past the procedure depth bound stops instead of recursing without bound.
    let deep = vec![b'{'; postscript::MAX_PROCEDURE_DEPTH + 100];
    let mut scanner = postscript::Scanner::new(&deep, 0);
    assert!(scanner.token().is_some());
    // An odd hex digit is padded with a zero nibble.
    let mut scanner = postscript::Scanner::new(b"<abc>", 0);
    assert_eq!(
        scanner.token(),
        Some(postscript::Token::String(vec![0xab, 0xc0]))
    );
    // Hex image data without a closing `>` stops at the end of the source.
    let mut scanner = postscript::Scanner::new(b"41", 0);
    scanner.skip_image_data();
    assert_eq!(scanner.pos, 2);
    let mut empty = postscript::Scanner::new(b"", 0);
    empty.skip_image_data();
    assert_eq!(empty.pos, 0);
}

#[test]
fn parse_eps_and_header_bridge_agree_with_comment_scanning() {
    let ps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 20 10\n%%Pages: 1\n%%LanguageLevel: 2\n%%Creator: (Some App (1.0))\n%%Title: (Drawing)\nnewpath 0 0 moveto 10 10 lineto stroke showpage\n";
    let document = Document::parse_eps(ps).expect("plain EPS parses");
    let bridged = document.header.eps_comments();
    let read = Comments::read(ps);
    assert_eq!(bridged, read);
    assert_eq!(bridged, Comments::from_header(&document.header));
    assert_eq!(bridged.creator.as_deref(), Some("Some App (1.0)"));
    assert_eq!(bridged.title.as_deref(), Some("Drawing"));
    assert_eq!(bridged.pages, Some(1));
    assert_eq!(bridged.language_level, Some(2));
    assert_eq!(bridged.page_box(), Some([0.0, 0.0, 20.0, 10.0]));

    // A DOS EPS binary header is peeled off before the PostScript parses.
    let tiff = b"II*\0tiff";
    let file = wrap(ps, Some(tiff), None).expect("wraps");
    let from_dos = Document::parse_eps(&file).expect("DOS EPS parses");
    assert_eq!(from_dos.pages, document.pages);
    assert_eq!(from_dos.header, document.header);
    assert_eq!(sections(&file).map(|parts| parts.tiff), Ok(Some(&tiff[..])));

    // A damaged preview range is refused by `sections`, but the valid PostScript section is
    // still parsed: a reader that only parses the program does not need the previews.
    let mut damaged_preview = file.clone();
    damaged_preview[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
    damaged_preview[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(sections(&damaged_preview), Err(Error::OutsideFile));
    let from_damaged_preview =
        Document::parse_eps(&damaged_preview).expect("the program section is intact");
    assert_eq!(from_damaged_preview.header, document.header);
    // A damaged PostScript range is a container error, not a parse error.
    let mut damaged_program = file.clone();
    damaged_program[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    damaged_program[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        Document::parse_eps(&damaged_program),
        Err(EpsDocumentError::Container(Error::OutsideFile))
    );
    // Malformed PostScript in the section is a parse error.
    let bad = b"%!PS-Adobe-3.0 EPSF-3.0\n(unterminated\n";
    assert!(matches!(
        Document::parse_eps(bad),
        Err(EpsDocumentError::Parse(_))
    ));
    // The error type carries a message and a source.
    let error = EpsDocumentError::from(Error::TooLarge);
    assert!(error.to_string().contains("EPS container"));
    assert!(std::error::Error::source(&error).is_some());
}

#[test]
fn header_bridge_carries_the_trailer_box_the_comment_reader_finds() {
    let deferred = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: (atend)\n%%EndComments\nnewpath\n%%Trailer\n%%BoundingBox: 1 2 3 4\n%%EOF\n";
    let document = Document::parse_eps(deferred).expect("parses");
    // The token-stream header does not interpret `(atend)`; it applies the trailer's DSC line
    // as an ordinary top-level comment, and the bridge carries that box.
    assert_eq!(
        document.header.eps_comments().bounding_box,
        Some([1.0, 2.0, 3.0, 4.0])
    );
    assert_eq!(
        Comments::read(deferred).bounding_box,
        Some([1.0, 2.0, 3.0, 4.0])
    );
    // The tokenizer still sees the DSC header lines in the bridged document.
    let tokens = crate::tokenize("%%BoundingBox: (atend)\n").expect("tokenizes");
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Dsc));
}

#[test]
fn dos_helper_and_wrap_round_trip_through_sections() {
    let ps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 1 1\n";
    let file = dos(ps, b"WMF", b"TIFF");
    let parts = sections(&file).expect("sections");
    assert_eq!(parts.postscript, ps);
    assert_eq!(parts.metafile, Some(&b"WMF"[..]));
    assert_eq!(parts.tiff, Some(&b"TIFF"[..]));
    assert_eq!(wrap(ps, Some(b"TIFF"), Some(b"WMF")).expect("wrap"), file);
}
