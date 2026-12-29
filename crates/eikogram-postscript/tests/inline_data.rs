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
fn indirect_read_through_a_named_image_procedure_is_rejected() {
    let source = b"/picstr 3 string def /rd { currentfile picstr readhexstring pop } bind def\n\
                   3 1 8 [3 0 0 1 0 0] { rd } image\nff00ff\nshowpage";
    assert_eq!(
        Document::parse_bytes(source),
        Err(ParseError::UnsupportedInlineData {
            line: 1,
            column: 28
        })
    );
}

#[test]
fn indirect_read_through_a_loaded_image_procedure_is_rejected() {
    let source = b"/rd { currentfile picstr readhexstring pop } def\n\
                   3 1 8 [3 0 0 1 0 0] /rd load image\nff00ff\nshowpage";
    assert_eq!(
        Document::parse_bytes(source),
        Err(ParseError::UnsupportedInlineData { line: 1, column: 7 })
    );
}

#[test]
fn indirect_read_through_exec_is_rejected() {
    let source = b"{ currentfile 3 string readstring pop } exec\nabcstroke";
    assert_eq!(
        Document::parse_bytes(source),
        Err(ParseError::UnsupportedInlineData { line: 1, column: 3 })
    );
}

#[test]
fn indirect_read_through_repeat_is_rejected() {
    for source in [
        b"{ currentfile 1 string readstring pop pop } 2 repeat\nxy stroke".as_slice(),
        b"2 { currentfile 1 string readstring pop pop } repeat\nxy stroke",
    ] {
        assert_eq!(
            Document::parse_bytes(source),
            Err(ParseError::UnsupportedInlineData {
                line: 1,
                column: if source.starts_with(b"2") { 5 } else { 3 },
            })
        );
    }
}

#[test]
fn indirect_read_through_cvx_exec_fails_before_lexing_the_payload() {
    let source = b"{ currentfile 3 string readstring pop } cvx exec\n(x(stroke";
    assert_eq!(
        Document::parse_bytes(source),
        Err(ParseError::UnsupportedInlineData { line: 1, column: 3 })
    );
}

#[test]
fn indirect_reads_through_control_operators_fail_before_ascii_or_binary_payloads() {
    for expression in [
        "true { currentfile 3 string readstring pop } if",
        "true { currentfile 3 string readstring pop } {} ifelse",
        "false {} { currentfile 3 string readstring pop } ifelse",
        "{ currentfile 3 string readstring pop exit } loop",
        "1 1 1 { pop currentfile 3 string readstring pop } for",
        "[1] { pop currentfile 3 string readstring pop } forall",
        "{ currentfile 3 string readstring pop } stopped",
        "/rd { currentfile 3 string readstring pop } def true { rd } if",
    ] {
        assert_rejected_before_payload(expression);
    }
}

#[test]
fn indirect_reads_through_immediate_names_fail_before_the_payload() {
    assert_rejected_before_payload("/rd { currentfile 3 string readstring pop } def //rd exec");
    assert_rejected_before_payload(
        "/rd { currentfile buf readstring pop } def /run { //rd exec } def run",
    );
}

#[test]
fn indirect_reads_through_dictionary_get_fail_before_the_payload() {
    for expression in [
        "/d << /rd { currentfile 3 string readstring pop } >> def d /rd get exec",
        "/d 1 dict def d /rd { currentfile 3 string readstring pop } put d /rd get exec",
        "/d 1 dict def d begin /rd { currentfile 3 string readstring pop } def end d /rd get exec",
        "/rd { currentfile 3 string readstring pop } def currentdict /rd get exec",
        "/d << /rd { currentfile buf readstring pop } >> def /run { d /rd get exec } def run",
        "/d << /rd {} >> def /run { d /rd get exec } def run d /rd { currentfile buf readstring pop } put run",
    ] {
        assert_rejected_before_payload(expression);
    }
}

#[test]
fn cached_callers_follow_forward_references_and_rebound_aliases() {
    for expression in [
        "/rd { currentfile buf readstring pop } def /a { missing } def /b { a } def b /missing /rd load def b",
        "/rd { currentfile buf readstring pop } def /a {} def /b { a } def /c /b load def /d { c } def d /a /rd load def d",
        "/rd { currentfile buf readstring pop } def /a { b } def /b { a } def a /b /rd load def a",
    ] {
        assert_rejected_before_payload(expression);
    }
}

fn assert_rejected_before_payload(expression: &str) {
    for payload in [b"abc stroke".as_slice(), b"\xff\xfe\xfd stroke"] {
        let mut source = format!("{expression}\n").into_bytes();
        source.extend_from_slice(payload);
        assert_eq!(
            Document::parse_bytes(&source),
            Err(ParseError::UnsupportedInlineData {
                line: 1,
                column: expression.find("currentfile").unwrap() + 1,
            }),
            "{expression} {payload:?}"
        );
    }
}

#[test]
fn untaken_branches_and_unrelated_dictionary_entries_do_not_read() {
    for expression in [
        "false { currentfile buf readstring pop } if",
        "false { currentfile buf readstring pop } {} ifelse",
        "true {} { currentfile buf readstring pop } ifelse",
        "/rd { currentfile buf readstring pop } def //rd pop",
        "/rd { currentfile buf readstring pop } def /rd exec",
        "/d << /rd { currentfile buf readstring pop } /other {} >> def d /other get exec",
        "/d << /rd { currentfile buf readstring pop } >> def /e << /rd {} >> def e /rd get exec",
    ] {
        let doc = Document::parse(&format!("{expression} stroke")).unwrap();
        assert_eq!(doc.pages[0].ops.last(), Some(&Op::Stroke), "{expression}");
    }
}

#[test]
fn indirect_read_keeps_the_original_position_across_aliases_and_consumers() {
    let definitions = "/rd {\n  currentfile buf readstring pop } bind def\n\
                       /wrapper { rd } def /alias /wrapper load def\n";
    for expression in [
        "rd",
        "wrapper",
        "alias",
        "/rd load exec",
        "/rd cvx exec",
        "{ /rd load exec } exec",
        "/first { second } def /second { first rd } def first",
        "/inner { (x) } def /outer { inner } def outer /inner /rd load def outer",
        "{ alias } imagemask",
        "/alias load false 3 colorimage",
        "<< /DataSource /rd load >> image",
        "2 /rd load repeat",
    ] {
        let mut source = format!("{definitions}{expression}\n").into_bytes();
        source.extend_from_slice(b"\xff)}");
        assert_eq!(
            Document::parse_bytes(&source),
            Err(ParseError::UnsupportedInlineData { line: 2, column: 3 }),
            "{expression}"
        );
    }
}

#[test]
fn indirect_read_resolves_wrapper_names_when_the_wrapper_runs() {
    let source = b"/wrapper { rd } def\n/rd { currentfile buf readstring pop } def\n\
                   /wrapper load image\n\xff";
    assert_eq!(
        Document::parse_bytes(source),
        Err(ParseError::UnsupportedInlineData { line: 2, column: 7 })
    );
}

#[test]
fn unused_or_redefined_readers_do_not_taint_other_procedures() {
    for expression in [
        "/rd load pop",
        "/rd load pop { (pixels) } image",
        "/rd { (pixels) } def { rd } image",
        "/wrapper { rd } def /rd { (pixels) } def wrapper",
        "/first { second } def /second { first } def first",
        "/rd (pixels) def rd image",
        "{ /rd (rd) % rd\n } exec",
        "{ rd } pop",
        "2 { (pixels) } repeat",
        "{ (pixels) } cvx exec",
    ] {
        let source = format!("/rd {{ currentfile buf readstring pop }} def\n{expression} stroke");
        let doc = Document::parse(&source).unwrap();
        assert_eq!(doc.pages[0].ops.last(), Some(&Op::Stroke), "{expression}");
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
