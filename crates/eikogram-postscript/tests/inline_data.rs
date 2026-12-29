use eikogram_postscript::{tokenize, Document, Op, Page, ParseError};

fn unsupported(keyword: &str) -> Op {
    Op::Unsupported {
        keyword: keyword.into(),
    }
}

#[test]
fn readstring_skips_exactly_the_buffer_size_and_preserves_the_program() {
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
}

#[test]
fn both_readers_use_decoded_literal_lengths_or_decimal_capacity() {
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
        for (reader, data) in [
            ("readstring", b"\xff)".as_slice()),
            ("readhexstring", b" f F\n2\t9"),
        ] {
            let mut source = format!("currentfile {buffer} {reader} pop\n").into_bytes();
            source.extend_from_slice(data);
            // The 'f' in fill must not be taken for another hex digit.
            source.extend_from_slice(b"fill showpage");
            let doc = Document::parse_bytes(&source).unwrap();
            assert_eq!(doc.pages.len(), 1);
            assert!(
                doc.pages[0]
                    .ops
                    .ends_with(&[unsupported(reader), unsupported("pop"), Op::Fill]),
                "{buffer:?} {reader}"
            );
        }
    }
}

#[test]
fn repeated_reads_resume_immediately_and_text_api_agrees() {
    let source = "currentfile 2 string readstring pop  }currentfile 1 string readhexstring pop\nFFshowpage\ncurrentfile () readstring pop stroke";
    let doc = Document::parse(source).unwrap();
    assert_eq!(doc.pages.len(), 2);
    assert_eq!(doc.pages[1].ops.last(), Some(&Op::Stroke));
    assert_eq!(Document::parse_bytes(source.as_bytes()).unwrap(), doc);
    assert!(tokenize("currentfile 1 string readstring pop )").is_err());
}

#[test]
fn image_dictionaries_skip_opaque_data_through_the_first_ascii85_terminator() {
    for operator in ["image", "imagemask"] {
        for chain in ["", " /FlateDecode filter"] {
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
}

#[test]
fn unsupported_currentfile_expressions_fail_before_lexing_the_payload() {
    for expression in [
        "/buf 3 string def currentfile buf readstring pop",
        "3 string currentfile exch readstring pop",
        "currentfile 3 string readline pop",
        "currentfile /ASCII85Decode filter false 3 colorimage",
        "<< /DataSource currentfile /ASCII85Decode filter >> colorimage",
        "currentfile 16#3 string readstring pop",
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
fn procedure_image_sources_are_rejected_before_the_payload_is_scanned() {
    for expression in [
        "{ currentfile 3 string readhexstring pop } false 3 colorimage",
        "{ currentfile 3 string readhexstring pop } executeonly false 3 colorimage",
        "{ currentfile buf readstring pop } bind executeonly image",
        "{ currentfile buf readstring pop } readonly executeonly imagemask",
        "{ currentfile buf readstring pop } { (g) } { (b) } executeonly true 3 colorimage",
        "1 1 8 [1 0 0 -1 0 1] { currentfile buf readstring pop } image",
        "{ currentfile 1 string readstring pop } bind imagemask",
        "{ currentfile buf readstring pop } { (g) } { (b) } true 3 colorimage",
        "<< /DataSource { currentfile buf readhexstring pop } /Width 1 >> image",
        "<< /DataSource [ { currentfile buf readstring pop } ] >> imagemask",
    ] {
        for payload in [b"stroke showpage".as_slice(), b"\xff)}"] {
            let mut source = format!("%!PS\n{expression}\n").into_bytes();
            source.extend_from_slice(payload);
            assert_eq!(
                Document::parse_bytes(&source),
                Err(ParseError::UnsupportedInlineData {
                    line: 2,
                    column: expression.find("currentfile").unwrap() + 1,
                }),
                "{expression} {payload:?}"
            );
        }
    }
}

#[test]
fn only_the_procedure_used_as_an_image_source_triggers_rejection() {
    for expression in [
        "/reader { currentfile buf readstring pop } bind def (pixels) image",
        "{ currentfile buf readstring pop } executeonly pop { (pixels) } image",
        "{ (pixels) } executeonly false 3 colorimage",
        "{ currentfile buf readstring pop } pop { (pixels) } false 3 colorimage",
        "{ currentfile buf readstring pop } { (pixels) } image",
        "<< /Other { currentfile buf readstring pop } /DataSource (pixels) >> image",
        "<< /DataSource { currentfile buf readstring pop } >> pop (pixels) image",
        "{ /currentfile (currentfile) % currentfile\n } imagemask",
        "{ { currentfile buf readstring pop } false 3 colorimage } pop",
    ] {
        let document = Document::parse(&format!("{expression} stroke")).unwrap();
        assert_eq!(
            document.pages[0].ops.last(),
            Some(&Op::Stroke),
            "{expression}"
        );
    }
}

#[test]
fn comments_literals_and_procedures_do_not_execute_reads() {
    let source = b"% currentfile 1 string readstring pop\n\
                   (currentfile) /currentfile \
                   { { currentfile 1 string readstring pop } currentfile buf readline } stroke";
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
