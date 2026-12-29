use eikogram_postscript::lexer::{tokenize_program, ProgramError};
use eikogram_postscript::{postscript_to_drawing, tokenize, Document, Op, ParseError, TokenKind};

#[test]
fn unmatched_braces_fail_before_projection_even_after_a_painted_page() {
    for prefix in ["%!PS\n", "%!PS\n0 0 moveto 10 10 lineto stroke showpage\n"] {
        let line = prefix.lines().count() + 1;
        for (brace, expected) in [
            (
                "}",
                ParseError::UnexpectedClose {
                    value: "}".into(),
                    line,
                    column: 1,
                },
            ),
            (
                "{",
                ParseError::Unterminated {
                    value: "{".into(),
                    line,
                    column: 1,
                },
            ),
        ] {
            let source = format!("{prefix}{brace}\n");
            assert_eq!(Document::parse(&source), Err(expected));
            let loss = postscript_to_drawing(&source).unwrap_err();
            assert_eq!(loss.entries()[0].code, "parse");
        }
    }
}

#[test]
fn procedure_syntax_is_checked_inside_arrays_and_dictionaries() {
    for source in ["[ } ]", "<< /k { >>", "{ { }", "{} } {"] {
        assert!(
            matches!(
                Document::parse(source),
                Err(ParseError::UnexpectedClose { .. } | ParseError::Unterminated { .. })
            ),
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
    assert_eq!(tokens, tokenize_program(source.as_bytes()).unwrap());
    let last = tokens.last().unwrap();
    assert_eq!(last.kind, TokenKind::Operator);
    assert_eq!(last.value, b"showpage");
    assert_eq!(last.position(), (4, 1));
    assert_eq!(tokens[tokens.len() - 2].value, b"image");
    assert_eq!(Document::parse(source).unwrap().pages.len(), 1);
    assert!(matches!(
        Document::parse(&format!("{source}}}")),
        Err(ParseError::UnexpectedClose {
            line: 5,
            column: 1,
            ..
        })
    ));
    assert!(matches!(
        Document::parse(&format!("{source}{{")),
        Err(ParseError::Unterminated {
            line: 5,
            column: 1,
            ..
        })
    ));
    let truncated = source.replace("~>", "");
    assert!(matches!(
        Document::parse(&truncated),
        Err(ParseError::Lex(_))
    ));
    assert!(tokenize(&truncated).is_err());
}

#[test]
fn tokenizing_an_image_procedure_does_not_consume_the_following_source() {
    let source =
        "/draw { 1 1 8 [1 0 0 1 0 0] currentfile /ASCII85Decode filter image } def showpage";
    let tokens = tokenize(source).unwrap();
    assert_eq!(tokens.last().unwrap().value, b"showpage");
    assert!(matches!(
        Document::parse(source),
        Err(ParseError::UnsupportedInlineData { .. })
    ));
}

#[test]
fn binary_readstring_does_not_end_a_procedure_or_swallow_the_next_token() {
    let source = "%!PS\ncurrentfile 3 string readstring pop\n}}} showpage\n";
    let tokens = tokenize_program(source.as_bytes()).unwrap();
    assert_eq!(tokenize(source).unwrap(), tokens);
    assert_eq!(tokens[4].value, b"pop");
    assert_eq!(tokens[5].value, b"showpage");
    assert_eq!(tokens[5].position(), (3, 5));
    assert_eq!(Document::parse(source).unwrap().pages.len(), 1);
    assert!(matches!(
        Document::parse(&format!("{source}{{")),
        Err(ParseError::Unterminated {
            line: 4,
            column: 1,
            ..
        })
    ));
    let bytes = b"currentfile 5 string readstring pop\r\n \xff\0}\nshowpage";
    assert_eq!(Document::parse_bytes(bytes).unwrap().pages.len(), 1);
}

#[test]
fn binary_open_brace_cannot_hide_the_next_image_instruction() {
    let source = concat!(
        "currentfile 1 string readstring pop\r\n{",
        "1 1 8 [1 0 0 1 0 0] currentfile /ASCII85Decode filter image\n",
        "!!!!!~>showpage\n",
    );
    let tokens = tokenize(source).unwrap();
    assert_eq!(tokens, tokenize_program(source.as_bytes()).unwrap());
    assert_eq!(tokens[5].value, b"1");
    assert_eq!(tokens[5].position(), (2, 2));
    assert_eq!(tokens.last().unwrap().position(), (3, 8));
    assert_eq!(Document::parse(source).unwrap().pages.len(), 1);
}

#[test]
fn direct_ascii85_images_allow_one_flate_filter_and_resume_at_the_terminator() {
    for operator in ["image", "imagemask"] {
        let source = format!(
            "1 1 8 [1 0 0 1 0 0] currentfile /ASCII85Decode filter /FlateDecode filter {operator}\n\
             !!!!!~>showpage\n"
        );
        let tokens = tokenize(&source).unwrap();
        assert_eq!(tokens, tokenize_program(source.as_bytes()).unwrap());
        assert_eq!(tokens[tokens.len() - 2].value, operator.as_bytes());
        assert_eq!(tokens.last().unwrap().value, b"showpage");
        assert_eq!(tokens.last().unwrap().position(), (2, 8));
        assert_eq!(Document::parse(&source).unwrap().pages.len(), 1);
        assert!(matches!(
            Document::parse(&format!("{source}}}")),
            Err(ParseError::UnexpectedClose {
                line: 3,
                column: 1,
                ..
            })
        ));
        let truncated = source.replace("~>", "");
        assert!(tokenize(&truncated).is_err());
        assert!(matches!(
            Document::parse(&truncated),
            Err(ParseError::Lex(_))
        ));
    }
}

#[test]
fn direct_images_reject_unknown_or_repeated_filters_before_the_payload() {
    for chain in [
        "/RunLengthDecode filter",
        "/FlateDecode filter /FlateDecode filter",
    ] {
        let source =
            format!("1 1 8 [1 0 0 1 0 0] currentfile /ASCII85Decode filter {chain} image\n!!!!!~>");
        assert!(matches!(
            Document::parse(&source),
            Err(ParseError::UnsupportedInlineData { .. })
        ));
    }
}

#[test]
fn a_dynamic_buffer_length_is_a_typed_lexical_failure() {
    let source = "currentfile size string readstring pop\n}";
    assert_eq!(
        tokenize_program(source.as_bytes()),
        Err(ProgramError::UnsupportedInlineData(1, 1))
    );
    assert_eq!(
        Document::parse(source),
        Err(ParseError::UnsupportedInlineData { line: 1, column: 1 })
    );
}
