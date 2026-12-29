use eikogram_postscript::{Document, Op, Page, ParseError};

#[test]
fn stray_closing_braces_report_their_location() {
    for (source, line, column) in [
        ("%!PS\n}\n", 2, 1),
        ("} { showpage }", 1, 1),
        ("10 20 moveto } stroke", 1, 14),
        ("newpath stroke showpage\n}", 2, 1),
        ("{ stroke } }", 1, 12),
        ("{{ showpage }}}", 1, 15),
        ("<< /x } >>", 1, 7),
        ("[ 1 } 2 ]", 1, 5),
    ] {
        assert_eq!(
            Document::parse_bytes(source.as_bytes()),
            Err(ParseError::UnexpectedClose {
                value: "}".into(),
                line,
                column,
            }),
            "{source:?}"
        );
    }
}

#[test]
fn eof_reports_the_innermost_open_procedure() {
    for (source, line, column) in [
        ("{", 1, 1),
        ("%!PS\n/draw { showpage\n", 2, 7),
        ("{ { stroke }", 1, 1),
        ("{\n  { stroke", 2, 3),
    ] {
        assert_eq!(
            Document::parse_bytes(source.as_bytes()),
            Err(ParseError::Unterminated {
                value: "{".into(),
                line,
                column,
            }),
            "{source:?}"
        );
    }
}

#[test]
fn nested_procedures_leave_the_surrounding_operators_intact() {
    let document = Document::parse_bytes(b"newpath { { showpage } fill } stroke showpage")
        .expect("balanced nested procedures");
    assert_eq!(document.pages, [Page::new(vec![Op::Newpath, Op::Stroke])]);
}
