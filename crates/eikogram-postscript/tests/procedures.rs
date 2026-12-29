use eikogram_postscript::{
    postscript_to_drawing, tokenize, Document, LexErrorKind, Op, ParseError, TokenKind,
};

#[test]
fn unmatched_braces_fail_before_projection_even_after_a_painted_page() {
    for prefix in ["%!PS\n", "%!PS\n0 0 moveto 10 10 lineto stroke showpage\n"] {
        for (brace, message) in [("}", "unmatched '}'"), ("{", "unbalanced procedure braces")] {
            let source = format!("{prefix}{brace}\n");
            let error = Document::parse(&source).unwrap_err();
            assert_eq!(
                error,
                ParseError::Syntax {
                    message,
                    line: prefix.lines().count() + 1,
                    column: 1,
                }
            );
            let loss = postscript_to_drawing(&source).unwrap_err();
            assert_eq!(loss.entries()[0].code, "parse");
        }
    }
}

#[test]
fn procedure_syntax_is_checked_inside_arrays_and_dictionaries() {
    for source in ["[ } ]", "<< /k { >>", "{ { }", "{} } {"] {
        assert!(
            matches!(Document::parse(source), Err(ParseError::Syntax { .. })),
            "{source}"
        );
    }
    let doc = Document::parse("% }\n[ { { } } ] << /k { (}) } >> ({) show showpage").unwrap();
    assert_eq!(doc.pages[0].ops, [Op::Show { text: vec![b'{'] }]);
}

#[test]
fn ascii85_image_data_is_opaque_and_lexing_resumes_after_the_terminator() {
    let source =
        "%!PS\n1 1 8 [1 0 0 1 0 0] currentfile /ASCII85Decode filter image\n!!!!!~>\nshowpage\n";
    let tokens = tokenize(source).unwrap();
    let last = tokens.last().unwrap();
    assert_eq!(last.kind, TokenKind::Operator);
    assert_eq!(last.value, b"showpage");
    assert_eq!(last.position(), (4, 1));
    assert_eq!(tokens[tokens.len() - 2].value, b"image");
    assert_eq!(Document::parse(source).unwrap().pages.len(), 1);
    assert!(matches!(
        Document::parse(&format!("{source}}}")),
        Err(ParseError::Syntax { .. })
    ));
}

#[test]
fn binary_readstring_does_not_end_a_procedure_or_swallow_the_next_token() {
    let source = "%!PS\ncurrentfile 3 string readstring\n}}} pop showpage\n";
    let tokens = tokenize(source).unwrap();
    assert_eq!(tokens[4].value, b"pop");
    assert_eq!(tokens[4].position(), (3, 5));
    assert_eq!(Document::parse(source).unwrap().pages.len(), 1);
    assert!(matches!(
        Document::parse(&format!("{source}{{")),
        Err(ParseError::Syntax { .. })
    ));
    let bytes = b"currentfile 5 string readstring\r\n \xff\0}\nshowpage";
    assert_eq!(Document::parse_bytes(bytes).unwrap().pages.len(), 1);
}

#[test]
fn a_dynamic_buffer_length_is_a_typed_lexical_failure() {
    let error = Document::parse("currentfile size string readstring\n}").unwrap_err();
    let ParseError::Lex(error) = error else {
        panic!("expected a lexer error");
    };
    assert_eq!(error.kind, LexErrorKind::UnknownInlineLength);
    assert_eq!(error.source_position, (1, 25));
    assert!(error.message.contains("readstring"));
}
