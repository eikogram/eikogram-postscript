use eikogram_postscript::{postscript_bytes_to_drawing, tokenize, Document, Op, Page, ParseError};

fn unsupported(keyword: &str) -> Op {
    Op::Unsupported {
        keyword: keyword.into(),
    }
}

#[test]
fn readstring_consumes_exactly_the_requested_bytes() {
    let payload = b" \0\xff}(%\n%%Title: hidden\nshowpage{>";
    let mut source = format!(
        "%!PS\n%%Title: real\ncurrentfile {} string readstring\r\n",
        payload.len()
    )
    .into_bytes();
    source.extend_from_slice(payload);
    source.extend_from_slice(b"10 20 moveto stroke showpage");
    let document = Document::parse_bytes(&source).unwrap();
    assert_eq!(document.header.title.as_deref(), Some(b"real".as_slice()));
    assert_eq!(document.pages.len(), 1);
    assert_eq!(
        document.pages[0].ops,
        [
            unsupported("currentfile"),
            unsupported("string"),
            unsupported("readstring"),
            Op::Moveto { x: 10.0, y: 20.0 },
            Op::Stroke,
        ]
    );
}

#[test]
fn readstring_uses_the_size_of_a_named_buffer() {
    let source = b"%!PS\n/buf 3 string def\ncurrentfile buf readstring\n\
                   \xff\x00\xfe pop pop 0 0 moveto 1 1 lineto stroke showpage";
    let document = Document::parse_bytes(source).unwrap();
    assert_eq!(document.pages.len(), 1);
    assert!(document.pages[0].ops.ends_with(&[
        Op::Moveto { x: 0.0, y: 0.0 },
        Op::Lineto { x: 1.0, y: 1.0 },
        Op::Stroke,
    ]));
}

#[test]
fn exch_can_put_a_preallocated_buffer_after_currentfile() {
    let source = b"3 string currentfile exch readstring\n\xff\xfe\xfdstroke showpage";
    let document = Document::parse_bytes(source).unwrap();
    assert_eq!(
        document.pages,
        [Page::new(vec![
            unsupported("string"),
            unsupported("currentfile"),
            unsupported("exch"),
            unsupported("readstring"),
            Op::Stroke,
        ])]
    );
}

#[test]
fn readline_consumes_binary_data_only_through_the_line_ending() {
    for ending in [b"\n".as_slice(), b"\r", b"\r\n"] {
        let mut source = b"currentfile 10 string readline\n\xff\xfe".to_vec();
        source.extend_from_slice(ending);
        source.extend_from_slice(b"stroke showpage");
        let document = Document::parse_bytes(&source).unwrap();
        assert_eq!(
            document.pages,
            [Page::new(vec![
                unsupported("currentfile"),
                unsupported("string"),
                unsupported("readline"),
                Op::Stroke,
            ])]
        );
    }
}

#[test]
fn named_reads_use_the_latest_buffer_without_executing_procedure_bodies() {
    let source = b"/buf 3 string def\n\
                   { /buf 1 string def } pop\n\
                   currentfile buf readstring\n\xff(} pop pop\n\
                   buf currentfile exch readstring\n\xfe)} pop pop\n\
                   /buf <00> def currentfile buf readstring\n\xff}";
    assert!(matches!(
        Document::parse_bytes(source),
        Err(ParseError::UnexpectedClose {
            line: 8,
            column: 2,
            ..
        })
    ));
}

#[test]
fn missing_or_replaced_buffers_do_not_hide_program_text() {
    for prefix in [
        "currentfile buf readstring",
        "{ /buf 1 string def } currentfile buf readstring",
        "/buf 1 string def /buf 0 def currentfile buf readstring",
        "/buf 1 string def /buf {} def currentfile buf readline",
        "/buf 1 string def currentfile /buf readstring",
        "currentfile 1 string exch readstring",
    ] {
        let source = format!("{prefix}\n}}");
        assert!(
            matches!(
                Document::parse(&source),
                Err(ParseError::UnexpectedClose { .. })
            ),
            "{prefix}"
        );
    }
}

#[test]
fn readline_respects_buffer_capacity_and_validates_the_following_program() {
    let prefix = b"/buf 2 string def currentfile buf readline\r\n";
    let parse = |data: &[u8]| Document::parse_bytes(&[prefix.as_slice(), data].concat());
    assert!(parse(b"\xff\xfe").is_ok());
    assert!(matches!(
        parse(b"\xff\xfe\r\n}"),
        Err(ParseError::UnexpectedClose { .. })
    ));
    assert!(matches!(
        parse(b"\n}"),
        Err(ParseError::UnexpectedClose { .. })
    ));
    assert!(matches!(parse(b"\xff\xfe\xfd\n"), Err(ParseError::Lex(_))));
    assert!(matches!(parse(b"\xff\n\xfe"), Err(ParseError::Lex(_))));
}

#[test]
fn radix_readstring_lengths_consume_the_same_bytes_as_decimal_lengths() {
    for (literal, count) in [("16#3", 3), ("2#11", 3), ("16#A", 10), ("36#z", 35)] {
        let mut source = format!("currentfile {literal} string readstring\n").into_bytes();
        let mut decimal = format!("currentfile {count} string readstring\n").into_bytes();
        let mut data = b"}\xff(".to_vec();
        data.resize(count, b'}');
        data.extend_from_slice(b" stroke showpage");
        source.extend_from_slice(&data);
        decimal.extend_from_slice(&data);
        assert_eq!(
            Document::parse_bytes(&source).unwrap(),
            Document::parse_bytes(&decimal).unwrap(),
            "{literal}"
        );
        source.push(b'}');
        assert!(matches!(
            Document::parse_bytes(&source),
            Err(ParseError::UnexpectedClose { .. })
        ));
    }
}

#[test]
fn literal_read_buffers_use_their_decoded_lengths() {
    for buffer in [r"(\000x)", "<a b c>"] {
        let source = format!("currentfile {buffer} readstring\n}}(stroke");
        let document = Document::parse(&source).unwrap();
        assert_eq!(
            document.pages[0].ops,
            [
                unsupported("currentfile"),
                unsupported("readstring"),
                Op::Stroke
            ]
        );
    }
    let empty = "currentfile /ASCII85Decode filter 0 string readstring stroke";
    assert_eq!(
        Document::parse(empty).unwrap().pages[0].ops.last(),
        Some(&Op::Stroke)
    );
}

#[test]
fn literal_buffer_continuations_do_not_count_towards_the_read() {
    for eol in ["\n", "\r\n", "\r"] {
        let prefix = format!("currentfile (a\\{eol}b) readstring\n");
        let mut source = prefix.into_bytes();
        source.extend_from_slice(b"\xff(}stroke");
        assert!(
            matches!(
                Document::parse_bytes(&source),
                Err(ParseError::UnexpectedClose { column: 3, .. })
            ),
            "{eol:?}"
        );
    }
    let empty = "currentfile (\\\n) readstring\n}";
    assert!(matches!(
        Document::parse(empty),
        Err(ParseError::UnexpectedClose { .. })
    ));
}

#[test]
fn literal_buffer_newline_bytes_still_count_when_they_are_not_continuations() {
    for (buffer, payload) in [
        (r"(\n)", "}"),
        (r"(\012)", "}"),
        ("(\n)", "}"),
        ("(\r\n)", "}"),
        ("(\\\\\n)", "}}"),
    ] {
        let source = format!("currentfile {buffer} readstring\n{payload}stroke");
        assert_eq!(
            Document::parse(&source).unwrap().pages[0].ops.last(),
            Some(&Op::Stroke)
        );
    }
}

#[test]
fn repeated_reads_resume_at_the_next_byte_even_on_the_same_line() {
    let source =
        "currentfile 2 string readstring  }currentfile 1 string readstring\n{showpage\nfill";
    let document = Document::parse(source).unwrap();
    assert_eq!(document.pages.len(), 2);
    assert_eq!(document.pages[1], Page::new(vec![Op::Fill]));
    assert_eq!(Document::parse_bytes(source.as_bytes()).unwrap(), document);
}

#[test]
fn ascii85_filter_reads_through_eod_without_tokenizing_encoded_characters() {
    for consumer in ["8 string readstring", "flushfile", "image", "imagemask"] {
        let source =
            format!("currentfile /ASCII85Decode filter {consumer}\n87cUR\n(<%>)~>stroke showpage");
        let mut expected = vec![unsupported("currentfile"), unsupported("filter")];
        if consumer == "8 string readstring" {
            expected.extend([unsupported("string"), unsupported("readstring")]);
        } else {
            expected.push(unsupported(consumer));
        }
        expected.push(Op::Stroke);
        let document = Document::parse(&source).unwrap();
        assert_eq!(document.pages, [Page::new(expected)]);
        assert!(tokenize(&source).is_err());
    }
}

#[test]
fn direct_ascii85_filter_chains_consume_through_eod() {
    for (filters, consumer) in [
        ("/FlateDecode filter", "image"),
        ("/RunLengthDecode filter", "flushfile"),
        ("<< /Predictor 1 >> /FlateDecode filter", "image"),
        ("/RunLengthDecode filter", "imagemask"),
    ] {
        let source = format!(
            "1 1 8 [1 0 0 1 0 0] currentfile /ASCII85Decode filter {filters} {consumer}\n\
             9jqo^(%<~> stroke showpage"
        );
        assert_eq!(
            Document::parse_bytes(source.as_bytes()).unwrap().pages,
            [Page::new(vec![
                unsupported("currentfile"),
                unsupported("filter"),
                unsupported("filter"),
                unsupported(consumer),
                Op::Stroke,
            ])]
        );
        assert!(matches!(
            Document::parse(&format!("{source}}}")),
            Err(ParseError::UnexpectedClose { .. })
        ));
    }
}

#[test]
fn colorimage_reads_interleaved_ascii85_data_after_the_component_count() {
    for components in [3, 4] {
        let source = format!(
            "1 1 8 [1 0 0 1 0 0] currentfile /ASCII85Decode filter false {components} colorimage\n\
             9jqo^(%<~> stroke showpage"
        );
        let document = Document::parse_bytes(source.as_bytes()).unwrap();
        assert_eq!(document.pages.len(), 1);
        assert_eq!(document.pages[0].ops.last(), Some(&Op::Stroke));
        assert!(matches!(
            Document::parse(&format!("{source}}}")),
            Err(ParseError::UnexpectedClose { .. })
        ));
    }
}

#[test]
fn filter_parameters_and_chains_work_for_each_source_form() {
    let file = "currentfile /ASCII85Decode filter << /Predictor 1 >> /FlateDecode filter";
    for expression in [
        format!("{file} 16#3 string readstring"),
        format!("{file} false 3 colorimage"),
        format!("<< /DataSource {file} >> image"),
    ] {
        let source = format!("{expression}\n9jqo^(%<~>stroke showpage");
        let document = Document::parse(&source).unwrap();
        assert_eq!(document.pages.len(), 1, "{expression}");
        assert_eq!(
            document.pages[0].ops.last(),
            Some(&Op::Stroke),
            "{expression}"
        );
    }
}

#[test]
fn incomplete_file_expressions_do_not_consume_program_text() {
    for expression in [
        "currentfile /FlateDecode filter image",
        "currentfile /ASCII85Decode filter pop /FlateDecode filter image",
        "currentfile /ASCII85Decode filter /false 3 colorimage",
        "currentfile /ASCII85Decode filter false 2 colorimage",
        "currentfile /16#3 string readstring",
        "currentfile 2#3 string readstring",
        "currentfile 37#3 string readstring",
        "currentfile 16#100000003 string readstring",
    ] {
        let source = format!("{expression}\n}}  stroke");
        assert!(
            matches!(
                Document::parse(&source),
                Err(ParseError::UnexpectedClose { .. })
            ),
            "{expression}"
        );
    }
}

#[test]
fn image_dictionary_data_sources_consume_ascii85_before_resuming_the_program() {
    for operator in ["image", "imagemask"] {
        let source = format!(
            "<< /ImageType 1 /Width 1 /Height 1 /BitsPerComponent 1\n\
             /DataSource currentfile /ASCII85Decode filter\n\
             /Decode [0 1] /ImageMatrix [1 0 0 -1 0 1] >>\n\
             %%Image comment\n{operator}\n(<%>)~>stroke showpage"
        );
        let document = Document::parse(&source).unwrap();
        assert_eq!(
            document.pages,
            [Page::new(vec![
                unsupported("currentfile"),
                unsupported("filter"),
                unsupported(operator),
                Op::Stroke
            ])]
        );
        assert!(matches!(
            Document::parse(&format!("{source}}}")),
            Err(ParseError::UnexpectedClose { .. })
        ));
    }
}

#[test]
fn data_source_as_a_dictionary_value_does_not_replace_the_image_source() {
    for operator in ["image", "imagemask"] {
        let source = format!(
            "<< /DataSource currentfile /ASCII85Decode filter\n\
             /Label /DataSource >> {operator}\nz~>stroke showpage"
        );
        let document = Document::parse(&source).unwrap();
        assert_eq!(
            document.pages,
            [Page::new(vec![
                unsupported("currentfile"),
                unsupported("filter"),
                unsupported(operator),
                Op::Stroke,
            ])]
        );
        assert!(matches!(
            Document::parse(&format!("{source}}}")),
            Err(ParseError::UnexpectedClose { .. })
        ));
    }
}

#[test]
fn dictionary_keys_follow_complete_values_including_composites_and_filters() {
    let dictionary = "<< /Decode [0 1] /Options << /Key /DataSource >> /Proc { 1 2 } \
                      /DataSource currentfile /ASCII85Decode filter /FlateDecode filter \
                      /Label /DataSource";
    let source = format!("{dictionary} >> image\nz~>stroke");
    assert_eq!(
        Document::parse(&source).unwrap().pages[0].ops.last(),
        Some(&Op::Stroke)
    );
    let replaced = format!("{dictionary} /DataSource (other) >> image\nstroke");
    assert_eq!(
        Document::parse(&replaced).unwrap().pages[0].ops.last(),
        Some(&Op::Stroke)
    );
}

#[test]
fn only_the_consumed_dictionary_can_supply_the_image_data_source() {
    for prefix in [
        "<< /Other currentfile /ASCII85Decode filter >> image",
        "<< /Other << /DataSource currentfile /ASCII85Decode filter >> >> image",
        "<< /Other [ /DataSource currentfile /ASCII85Decode filter ] >> image",
        "<< /Other { /DataSource currentfile /ASCII85Decode filter } >> image",
        "<< /DataSource currentfile /ASCII85Decode filter /DataSource (other) >> image",
        "<< /DataSource currentfile /ASCII85Decode filter >> pop << >> image",
        "<< /DataSource currentfile /ASCII85Decode filter >> pop",
    ] {
        let source = format!("{prefix}\nstroke showpage");
        let document = Document::parse(&source).unwrap();
        assert_eq!(document.pages[0].ops.last(), Some(&Op::Stroke), "{prefix}");
    }
}

#[test]
fn projection_resumes_after_binary_data_and_checks_later_pages() {
    let mut source = b"%!PS\ncurrentfile 1 string readstring\n\xff\n\
                       newpath 0 0 moveto 10 10 lineto stroke showpage\n"
        .to_vec();
    let projected = postscript_bytes_to_drawing(&source).unwrap();
    assert_eq!(projected.drawing.items.len(), 1);
    source.extend_from_slice(b"[ << { { }");
    assert!(matches!(
        Document::parse_bytes(&source),
        Err(ParseError::Unterminated {
            line: 5,
            column: 6,
            ..
        })
    ));
    let error = postscript_bytes_to_drawing(&source).unwrap_err();
    assert_eq!(error.entries()[0].code, "parse");
}

#[test]
fn closing_brace_after_data_has_its_original_byte_position() {
    for source in [
        b"currentfile 3 string readstring\n{\n\xff }".as_slice(),
        b"currentfile /ASCII85Decode filter 4 string readstring\nz\n~>}",
    ] {
        assert!(matches!(
            Document::parse_bytes(source),
            Err(ParseError::UnexpectedClose {
                line: 3,
                column: 3,
                ..
            })
        ));
    }
}

#[test]
fn lookalikes_do_not_hide_program_text() {
    for source in [
        "% currentfile 1 string readstring\n}",
        "(currentfile 1 string readstring) }",
        "/currentfile 1 string readstring }",
        "currentfile 1 string /readstring }",
        "{ currentfile 1 string readstring } }",
        "currentfile /ASCII85Decode filter pop }",
        "currentfile 1 string readstring >)",
        "currentfile /ASCII85Decode filter 4 string readstring\nz~>>",
    ] {
        assert!(Document::parse(source).is_err(), "{source:?}");
    }
}

#[test]
fn procedure_bodies_are_scanned_without_performing_file_reads() {
    let source = "{ { currentfile 9 string readstring } currentfile /ASCII85Decode filter flushfile } stroke";
    assert_eq!(
        Document::parse(source).unwrap().pages,
        [Page::new(vec![Op::Stroke])]
    );
}

#[test]
fn invalid_utf8_is_rejected_everywhere_outside_binary_data() {
    for source in [
        b"%\xff\ncurrentfile 1 string readstring\n\xfe".as_slice(),
        b"currentfile 1 string readstring\n\xff\xfe",
        b"{ (\xff) }",
        b"currentfile /ASCII85Decode filter 4 string readstring\n\xff~>",
    ] {
        assert!(matches!(
            Document::parse_bytes(source),
            Err(ParseError::Lex(_))
        ));
    }
    let source = b"currentfile 3 string readstring\n\xff\n\xfe %\xff";
    let Err(ParseError::Lex(error)) = Document::parse_bytes(source) else {
        panic!("invalid byte in a comment after binary data");
    };
    assert_eq!(error.source_position, (3, 4));
}

#[test]
fn truncated_data_is_a_parse_error() {
    for source in [
        "currentfile 3 string readstring\nab",
        "currentfile 9999999999999999999999999 string readstring\n",
        "currentfile /ASCII85Decode filter 4 string readstring\nz",
    ] {
        assert!(matches!(Document::parse(source), Err(ParseError::Lex(_))));
    }
}
