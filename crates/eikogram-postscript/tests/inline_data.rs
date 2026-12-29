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
