use eikogram_postscript::{tokenize, Document, Op, Page, ParseError};

fn unsupported(keyword: &str) -> Op {
    Op::Unsupported {
        keyword: keyword.into(),
    }
}

#[test]
fn string_reads_skip_exactly_the_buffer_capacity_and_resume_parsing() {
    let payload = b" \0\xff}(%\n%%Title: hidden\nshowpage{>";
    let mut source = format!(
        "%!PS\n%%Title: real\ncurrentfile {} string readstring pop\r\n",
        payload.len()
    )
    .into_bytes();
    source.extend_from_slice(payload);
    source.extend_from_slice(b"10 20 moveto stroke showpage");
    let document = Document::parse_bytes(&source).unwrap();
    assert_eq!(document.header.title.as_deref(), Some(b"real".as_slice()));
    assert_eq!(
        document.pages,
        [Page::new(vec![
            unsupported("currentfile"),
            unsupported("string"),
            unsupported("readstring"),
            unsupported("pop"),
            Op::Moveto { x: 10.0, y: 20.0 },
            Op::Stroke,
        ])]
    );

    for buffer in [
        r"(\000x)",
        "<a b c>",
        "(a\\\nb)",
        "(a\\\r\nb)",
        "(a\\\rb)",
        "(a\r\n)",
        r"(\n\012)",
        "2 string",
    ] {
        // The same two bytes in binary and hex. The 'f' in fill belongs
        // to the program even though it is also a valid hex digit.
        let mut source = format!("currentfile {buffer} readstring pop\n").into_bytes();
        source.extend_from_slice(b"\xff)stroke ");
        source.extend_from_slice(format!("currentfile {buffer} readhexstring pop\n").as_bytes());
        source.extend_from_slice(b" f F\n2\t9fill showpage");
        let doc = Document::parse_bytes(&source).unwrap();
        assert_eq!(doc.pages.len(), 1);
        let ops = &doc.pages[0].ops;
        assert!(
            ops.windows(3)
                .any(|chunk| chunk == [unsupported("readstring"), unsupported("pop"), Op::Stroke]),
            "{buffer:?}"
        );
        assert!(
            ops.ends_with(&[unsupported("readhexstring"), unsupported("pop"), Op::Fill]),
            "{buffer:?}"
        );
    }
}

#[test]
fn unrelated_instructions_before_currentfile_do_not_change_the_read() {
    for (prefix, op) in [
        ("/width 10 def", "def"),
        ("1 2 exch", "exch"),
        ("/stroke load", "load"),
    ] {
        let source = format!("{prefix} currentfile 1 string readstring pop\nXstroke");
        assert_eq!(
            Document::parse_bytes(source.as_bytes()).unwrap().pages,
            [Page::new(vec![
                unsupported(op),
                unsupported("currentfile"),
                unsupported("string"),
                unsupported("readstring"),
                unsupported("pop"),
                Op::Stroke,
            ])],
            "{prefix}"
        );
    }
}

#[test]
fn repeated_reads_resume_immediately_and_text_api_agrees() {
    let source = "currentfile 2 string readstring pop  }currentfile 1 string readhexstring pop\nFFshowpage\ncurrentfile () readstring pop stroke";
    let doc = Document::parse(source).unwrap();
    assert_eq!(doc.pages.len(), 2);
    assert_eq!(doc.pages[1].ops.last(), Some(&Op::Stroke));
    assert_eq!(Document::parse_bytes(source.as_bytes()).unwrap(), doc);
    assert_eq!(
        tokenize(source).unwrap(),
        eikogram_postscript::lexer::tokenize_program(source.as_bytes()).unwrap()
    );
}

#[test]
fn public_tokenizer_consumes_only_the_declared_payload() {
    let binary = "currentfile 1 string readstring pop )";
    let tokens = tokenize(binary).unwrap();
    assert_eq!(tokens.len(), 5);
    assert_eq!(tokens.last().unwrap().value, b"pop");
    let error = tokenize(&format!("{binary})")).unwrap_err();
    assert_eq!(error.source_position, (1, binary.len() + 1));
    assert_eq!(error.message, "unbalanced ')' outside a string literal");
    assert!(tokenize("currentfile 2 string readstring pop )").is_err());
}

#[test]
fn unrelated_currentfile_lookahead_preserves_the_next_read_and_positions() {
    let source = "currentfile\ncurrentfile (x) readstring pop\n}showpage";
    let tokens = tokenize(source).unwrap();
    assert_eq!(tokens.len(), 6);
    assert_eq!(tokens[1].value, b"currentfile");
    assert_eq!(tokens[1].position(), (2, 1));
    assert_eq!(tokens[5].value, b"showpage");
    assert_eq!(tokens[5].position(), (3, 2));
}

#[test]
fn ascii85_image_dictionaries_skip_opaque_data_and_resume_parsing() {
    assert_image_payload_skipped("");
}

#[test]
fn ascii85_flate_image_dictionaries_skip_opaque_data_and_resume_parsing() {
    assert_image_payload_skipped(" /FlateDecode filter");
}

#[test]
fn public_tokenizer_skips_dictionary_ascii85_payloads() {
    assert_dictionary_tokens("");
}

#[test]
fn public_tokenizer_skips_dictionary_ascii85_flate_payloads() {
    assert_dictionary_tokens(" /FlateDecode filter");
}

#[test]
fn a_dictionary_without_an_image_operator_cannot_hide_the_next_read() {
    let source = "<< /DataSource currentfile /ASCII85Decode filter >>\n\
                  currentfile 1 string readstring pop\n}showpage";
    let tokens = tokenize(source).unwrap();
    assert_eq!(tokens[5].value, b">>");
    assert_eq!(tokens[6].value, b"currentfile");
    assert_eq!(tokens[6].position(), (2, 1));
    assert_eq!(tokens[11].value, b"showpage");
    assert_eq!(tokens[11].position(), (3, 2));
    assert!(matches!(
        Document::parse(source),
        Err(ParseError::UnsupportedInlineData { .. })
    ));
}

fn assert_dictionary_tokens(chain: &str) {
    for operator in ["image", "imagemask"] {
        let source = format!(
            "%!PS\n<< /ImageType 1 /Width 1 /Height 1 /BitsPerComponent 8 /Decode [0 1] \
             /ImageMatrix [1 0 0 1 0 0] /DataSource currentfile /ASCII85Decode filter{chain} \
             >> {operator}\n!!}}{{>!~>\nshowpage\n"
        );
        let expected = eikogram_postscript::lexer::tokenize_program(source.as_bytes()).unwrap();
        assert_eq!(Document::parse(&source).unwrap().pages.len(), 1);
        let tokens = tokenize(&source).unwrap();
        assert_eq!(tokens, expected);
        assert_eq!(tokens[tokens.len() - 2].value, operator.as_bytes());
        assert_eq!(tokens.last().unwrap().value, b"showpage");
        assert_eq!(tokens.last().unwrap().position(), (4, 1));

        let truncated = source.replace("~>", "");
        let error = tokenize(&truncated).unwrap_err();
        assert_eq!(error.message, "unterminated inline ASCII85 data");
        assert_eq!(error.source_position, (3, 1));
    }
}

fn assert_image_payload_skipped(chain: &str) {
    for operator in ["image", "imagemask"] {
        let mut source = format!(
            "<< /ImageType 1 /Decode [0 1] /Options << /Key /DataSource >> /Proc {{ 1 2 }}\n\
                 /DataSource currentfile /ASCII85Decode filter{chain}\n\
                 /ImageMatrix [1 0 0 -1 0 1] /Label /DataSource >>\n\
                 %%Image comment\n{operator}\n"
        )
        .into_bytes();
        source.extend_from_slice(b"(<%>)\xff\n~>stroke showpage");
        let mut expected = vec![unsupported("currentfile"), unsupported("filter")];
        if !chain.is_empty() {
            expected.push(unsupported("filter"));
        }
        expected.extend([unsupported(operator), Op::Stroke]);
        assert_eq!(
            Document::parse_bytes(&source).unwrap().pages,
            [Page::new(expected)]
        );
        source.extend_from_slice(b"}~>");
        assert!(matches!(
            Document::parse_bytes(&source),
            Err(ParseError::Lex(_))
        ));
    }
}

#[test]
fn unsupported_currentfile_expressions_fail_before_lexing_the_payload() {
    for expression in [
        "/buf 3 string def currentfile buf readstring pop",
        "3 string currentfile exch readstring pop",
        "currentfile /buf 3 string def buf readstring pop",
        "currentfile 3 string exch readstring pop",
        "currentfile /buf load readstring pop",
        "currentfile 3 string readline pop",
        "currentfile /ASCII85Decode filter false 3 colorimage",
        "<< /DataSource currentfile /ASCII85Decode filter >> colorimage",
        "currentfile 16#3 string readstring pop",
        "{ currentfile 3 string readstring pop }",
        "/unused { { currentfile 3 string readhexstring pop } } def",
        "[ currentfile 3 string readstring pop ]",
        "<< /Other currentfile 3 string readstring pop >>",
        "[ << /DataSource currentfile /ASCII85Decode filter >> image ]",
        "currentfile -1 string readhexstring pop",
        "currentfile 1.0 string readstring pop",
        "currentfile 9999999999999999999999999 string readstring pop",
        "currentfile 3 string readstring",
        "currentfile 3 string readhexstring /pop",
        "currentfile /ASCII85Decode filter image",
        "<< /DataSource currentfile /FlateDecode filter >> image",
        "<< /DataSource currentfile /ASCII85Decode filter /RunLengthDecode filter >> image",
        "<< /DataSource currentfile /ASCII85Decode filter /FlateDecode filter /FlateDecode filter >> image",
        "<< /DataSource currentfile /ASCII85Decode filter << /Predictor 1 >> /FlateDecode filter >> image",
        "<< /DataSource currentfile /ASCII85Decode filter >> pop << >> image",
        "<< /Other currentfile /ASCII85Decode filter >> image",
        "<< /Other /DataSource currentfile /ASCII85Decode filter >> image",
        "<< /Other << /DataSource currentfile /ASCII85Decode filter >> >> image",
        "<< /DataSource currentfile /ASCII85Decode filter /DataSource (other) >> image",
    ] {
        let mut source = format!("%!PS\n{expression}\n").into_bytes();
        source.extend_from_slice(b"\xff)}~>stroke");
        assert_eq!(
            Document::parse_bytes(&source),
            Err(ParseError::UnsupportedInlineData {
                line: 2,
                column: expression.find("currentfile").unwrap() + 1,
            }),
            "{expression}"
        );
    }
}

#[test]
fn comments_strings_and_literal_names_are_not_file_operators() {
    let source = b"% currentfile 1 string readstring pop\n\
                   (currentfile) /currentfile \
                   { (currentfile) /currentfile } stroke";
    assert_eq!(
        Document::parse_bytes(source).unwrap().pages,
        [Page::new(vec![Op::Stroke])]
    );
}

#[test]
fn incomplete_or_malformed_data_is_an_error() {
    for source in [
        "currentfile 3 string readstring pop\nab",
        "currentfile 2 string readhexstring pop\nff0",
        "currentfile (x) readhexstring pop\n0}0",
        "<< /DataSource currentfile /ASCII85Decode filter >> image\nz~",
    ] {
        assert!(
            matches!(Document::parse(source), Err(ParseError::Lex(_))),
            "{source}"
        );
    }
}

#[test]
fn program_text_is_strict_utf8_even_in_comments_and_procedures() {
    for source in [
        b"%\xff\ncurrentfile 1 string readstring pop\n\xfe".as_slice(),
        b"{ (\xff) }",
        b"currentfile 1 string readstring pop\n\xff\xfe",
        b"<< /DataSource currentfile /ASCII85Decode filter >> image\nz~>\xff",
    ] {
        assert!(matches!(
            Document::parse_bytes(source),
            Err(ParseError::Lex(_))
        ));
    }
    let source = b"currentfile 3 string readstring pop\n\xff\n\xfe %\xff";
    let Err(ParseError::Lex(error)) = Document::parse_bytes(source) else {
        panic!("invalid byte in a comment after binary data");
    };
    assert_eq!(error.source_position, (3, 4));
}

#[test]
fn errors_after_data_keep_original_byte_positions() {
    for prefix in [
        b"currentfile 3 string readstring pop\n{\n\xff ".as_slice(),
        b"<< /DataSource currentfile /ASCII85Decode filter >> image\nz\n~>",
        b"currentfile (x) readhexstring pop\n\nff",
    ] {
        let parse = |tail: &[u8]| Document::parse_bytes(&[prefix, tail].concat());
        assert!(matches!(
            parse(b"}"),
            Err(ParseError::UnexpectedClose {
                line: 3,
                column: 3,
                ..
            })
        ));
        assert!(matches!(
            parse(b"{"),
            Err(ParseError::Unterminated {
                line: 3,
                column: 3,
                ..
            })
        ));
        for tail in [b")", b">"] {
            let Err(ParseError::Lex(err)) = parse(tail) else {
                panic!("expected lexical error at {tail:?}");
            };
            assert_eq!(err.source_position, (3, 3));
        }
    }
}
