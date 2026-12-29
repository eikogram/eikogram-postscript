use eikogram_postscript_ffi::*;
use std::{ffi::CStr, path::Path, ptr, slice};

unsafe fn bytes<'a>(view: PostscriptRsBytes) -> &'a [u8] {
    if view.len == 0 {
        assert!(view.ptr.is_null());
        &[]
    } else {
        assert!(!view.ptr.is_null());
        unsafe { slice::from_raw_parts(view.ptr, view.len) }
    }
}

#[test]
fn version_comes_from_the_package() {
    let version = unsafe { CStr::from_ptr(postscript_rs_version()) };
    assert_eq!(version.to_bytes(), env!("CARGO_PKG_VERSION").as_bytes());
}

#[test]
fn version_is_1_0_0() {
    let version = unsafe { CStr::from_ptr(postscript_rs_version()) };
    assert_eq!(version.to_bytes(), b"1.0.0");
}

#[test]
fn tokens_preserve_all_kinds_values_positions_and_literal_flags() {
    let source = b"1 add /name [] {} << >> (\\377\\000) <aB>\n%%Title: test\n".to_vec();
    unsafe {
        let result = postscript_rs_tokenize(source.as_ptr(), source.len());
        assert!(!result.is_null());
        // The handle owns its buffers independently of the input allocation.
        drop(source);
        assert_eq!(postscript_rs_result_status(result), PostscriptRsStatus::Ok);
        let expected: &[(PostscriptRsTokenKind, &[u8], usize, usize, u8)] = &[
            (PostscriptRsTokenKind::Number, b"1", 1, 1, 0),
            (PostscriptRsTokenKind::Operator, b"add", 1, 3, 0),
            (PostscriptRsTokenKind::Name, b"name", 1, 7, 1),
            (PostscriptRsTokenKind::ArrayOpen, b"[", 1, 13, 0),
            (PostscriptRsTokenKind::ArrayClose, b"]", 1, 14, 0),
            (PostscriptRsTokenKind::ProcOpen, b"{", 1, 16, 0),
            (PostscriptRsTokenKind::ProcClose, b"}", 1, 17, 0),
            (PostscriptRsTokenKind::DictOpen, b"<<", 1, 19, 0),
            (PostscriptRsTokenKind::DictClose, b">>", 1, 22, 0),
            (PostscriptRsTokenKind::String, b"\xff\0", 1, 25, 0),
            (PostscriptRsTokenKind::HexString, b"aB", 1, 36, 0),
            (PostscriptRsTokenKind::Dsc, b"Title: test", 2, 3, 0),
        ];
        assert_eq!(postscript_rs_token_count(result), expected.len());
        for (index, &(kind, value, line, column, literal)) in expected.iter().enumerate() {
            let token = postscript_rs_token(result, index);
            assert_eq!(token.kind, kind);
            assert_eq!(token.kind as u32, index as u32 + 1);
            assert_eq!(bytes(token.value), value);
            assert_eq!(
                (token.line, token.column, token.literal),
                (line, column, literal)
            );
            assert_eq!(
                postscript_rs_token(result, index).value.ptr,
                token.value.ptr
            );
        }
        let error = postscript_rs_error(result);
        assert!(bytes(error.message).is_empty());
        assert_eq!((error.line, error.column), (0, 0));
        for index in [expected.len(), usize::MAX] {
            let token = postscript_rs_token(result, index);
            assert_eq!(token.kind, PostscriptRsTokenKind::Invalid);
            assert!(bytes(token.value).is_empty());
            assert_eq!((token.line, token.column, token.literal), (0, 0, 0));
        }
        postscript_rs_result_free(result);
    }
}

#[test]
fn dictionary_image_payloads_are_opaque_through_the_c_tokenizer() {
    for chain in ["", " /FlateDecode filter"] {
        let source = format!(
            "%!PS\n<< /DataSource currentfile /ASCII85Decode filter{chain} >> image\n\
             !!}}{{>!~>\nshowpage\n"
        );
        unsafe {
            let result = postscript_rs_tokenize(source.as_ptr(), source.len());
            assert_eq!(postscript_rs_result_status(result), PostscriptRsStatus::Ok);
            let count = postscript_rs_token_count(result);
            assert_eq!(count, if chain.is_empty() { 8 } else { 10 });
            assert_eq!(
                bytes(postscript_rs_token(result, count - 2).value),
                b"image"
            );
            let last = postscript_rs_token(result, count - 1);
            assert_eq!(bytes(last.value), b"showpage");
            assert_eq!((last.line, last.column), (4, 1));
            postscript_rs_result_free(result);
        }
    }
}

#[test]
fn lexer_errors_keep_the_core_message_and_byte_position() {
    for (source, message, position) in [
        ("1\n )", "unbalanced ')' outside a string literal", (2, 2)),
        ("\n (abc", "unterminated string literal", (2, 2)),
        ("\n<az>", "invalid hex digit \"z\" in a hex string", (2, 3)),
    ] {
        unsafe {
            let result = postscript_rs_tokenize(source.as_ptr(), source.len());
            assert!(!result.is_null());
            assert_eq!(
                postscript_rs_result_status(result),
                PostscriptRsStatus::LexError
            );
            assert_eq!(postscript_rs_token_count(result), 0);
            assert_eq!(
                postscript_rs_token(result, 0).kind,
                PostscriptRsTokenKind::Invalid
            );
            let error = postscript_rs_error(result);
            assert_eq!(bytes(error.message), message.as_bytes());
            assert_eq!((error.line, error.column), position);
            postscript_rs_result_free(result);
        }
    }
}

#[test]
fn empty_input_and_empty_values_are_valid() {
    unsafe {
        for input in [ptr::null(), b"".as_ptr()] {
            let result = postscript_rs_tokenize(input, 0);
            assert!(!result.is_null());
            assert_eq!(postscript_rs_result_status(result), PostscriptRsStatus::Ok);
            assert_eq!(postscript_rs_token_count(result), 0);
            postscript_rs_result_free(result);
        }
        let source = b"() <> /";
        let result = postscript_rs_tokenize(source.as_ptr(), source.len());
        assert_eq!(postscript_rs_result_status(result), PostscriptRsStatus::Ok);
        assert_eq!(postscript_rs_token_count(result), 3);
        for index in 0..3 {
            assert!(bytes(postscript_rs_token(result, index).value).is_empty());
        }
        postscript_rs_result_free(result);
    }
}

#[test]
fn null_handles_have_documented_sentinels() {
    unsafe {
        assert_eq!(
            postscript_rs_result_status(ptr::null()),
            PostscriptRsStatus::InvalidInput
        );
        assert_eq!(postscript_rs_token_count(ptr::null()), 0);
        let token = postscript_rs_token(ptr::null(), 0);
        assert_eq!(token.kind, PostscriptRsTokenKind::Invalid);
        assert!(bytes(token.value).is_empty());
        let error = postscript_rs_error(ptr::null());
        assert!(bytes(error.message).is_empty());
        assert_eq!((error.line, error.column), (0, 0));
        postscript_rs_result_free(ptr::null_mut());
    }
}

#[test]
fn invalid_input_is_reported_without_lossy_conversion() {
    unsafe {
        for (input, len, message) in [
            (ptr::null(), 1, "null input with nonzero length"),
            (b"x".as_ptr(), usize::MAX, "input length exceeds isize::MAX"),
            (b"\xff".as_ptr(), 1, "input is not valid UTF-8"),
        ] {
            let result = postscript_rs_tokenize(input, len);
            assert!(!result.is_null());
            assert_eq!(
                postscript_rs_result_status(result),
                PostscriptRsStatus::InvalidInput
            );
            assert_eq!(postscript_rs_token_count(result), 0);
            let error = postscript_rs_error(result);
            assert_eq!(bytes(error.message), message.as_bytes());
            assert_eq!((error.line, error.column), (0, 0));
            postscript_rs_result_free(result);
        }
    }
}

#[test]
fn input_is_length_delimited_and_can_contain_nul() {
    unsafe {
        let source = b"(a\0b) )";
        let result = postscript_rs_tokenize(source.as_ptr(), 5);
        assert_eq!(postscript_rs_result_status(result), PostscriptRsStatus::Ok);
        assert_eq!(postscript_rs_token_count(result), 1);
        assert_eq!(bytes(postscript_rs_token(result, 0).value), b"a\0b");
        postscript_rs_result_free(result);
    }
}

#[test]
fn dsc_header_preserves_all_fields_and_owns_its_buffers() {
    let source = concat!(
        "%!PS-Adobe-3.0 EPSF-3.0\n",
        "%%BoundingBox: -2 +3 .5 6e1\n",
        "%%HiResBoundingBox: 1.25 -0.01 40 7\n",
        "%%Title: old\n%%Title: (Document: café\0title)\n",
        "%%Creator: Someone\n%%CreationDate: Today\n",
        "%%Pages: 00018446744073709551616 0001\n",
        "%%LanguageLevel: 00018446744073709551617\n",
        "{\n%%Title: procedure\n[\n%%Creator: array\n]\n}\n",
        "<<\n%%CreationDate: dictionary\n>>\n",
        "%%Custom: a\0b\n%%Custom: a\0b\n%%Pages: invalid\n",
        "%%EndComments\n%%EOF\n",
    )
    .as_bytes()
    .to_vec();
    let (expected, _) = eikogram_postscript_core::dsc::Header::from_tokens(
        &eikogram_postscript_core::tokenize(std::str::from_utf8(&source).unwrap()).unwrap(),
    );
    unsafe {
        let result = postscript_rs_tokenize(source.as_ptr(), source.len());
        drop(source);
        assert_eq!(postscript_rs_result_status(result), PostscriptRsStatus::Ok);
        let header = postscript_rs_header(result);
        assert!(!header.is_null());
        let second = postscript_rs_header(result);
        assert!(!second.is_null());
        postscript_rs_result_free(result);
        postscript_rs_header_free(second);

        let view = postscript_rs_header_view(header);
        assert_eq!(view.bounding_box.present, 1);
        assert_eq!(view.bounding_box.values, [-2.0, 3.0, 0.5, 60.0]);
        assert_eq!(Some(view.bounding_box.values), expected.bounding_box);
        assert_eq!(view.hires_bounding_box.present, 1);
        assert_eq!(view.hires_bounding_box.values, [1.25, -0.01, 40.0, 7.0]);
        assert_eq!(
            Some(view.hires_bounding_box.values),
            expected.hires_bounding_box
        );
        for (actual, expected) in [
            (view.title, b"(Document: caf\xc3\xa9\0title)".as_slice()),
            (view.creator, b"Someone"),
            (view.creation_date, b"Today"),
            (view.page_count, b"18446744073709551616"),
            (view.pages, b"1"),
            (view.language_level, b"18446744073709551617"),
        ] {
            assert_eq!(bytes(actual), expected);
        }
        // EPSF follows the core Header, including its current false default.
        assert_eq!(view.epsf, u8::from(expected.epsf));
        assert_eq!(postscript_rs_header_custom_count(header), 2);
        assert_eq!(
            postscript_rs_header_custom_count(header),
            expected.custom.len()
        );
        for (index, expected) in expected.custom.iter().enumerate() {
            let key = postscript_rs_header_custom(header, index);
            assert_eq!(bytes(key), expected);
            assert_eq!(postscript_rs_header_custom(header, index).ptr, key.ptr);
        }
        for index in [2, usize::MAX] {
            assert!(bytes(postscript_rs_header_custom(header, index)).is_empty());
        }
        assert_eq!(postscript_rs_header_view(header).title.ptr, view.title.ptr);
        assert_eq!(bytes(view.title), b"(Document: caf\xc3\xa9\0title)");
        postscript_rs_header_free(header);
    }
}

#[test]
fn dsc_header_distinguishes_absent_fields_from_zero_values() {
    unsafe {
        for source in [
            b"".as_slice(),
            b"%%BoundingBox: 0 0 0 0\n%%Pages: 00 00\n%%LanguageLevel: 00\n",
        ] {
            let result = postscript_rs_tokenize(source.as_ptr(), source.len());
            let header = postscript_rs_header(result);
            assert!(!header.is_null());
            postscript_rs_result_free(result);
            let view = postscript_rs_header_view(header);
            assert_eq!(view.bounding_box.present, u8::from(!source.is_empty()));
            assert_eq!(view.bounding_box.values, [0.0; 4]);
            assert_eq!(view.hires_bounding_box.present, 0);
            assert_eq!(view.hires_bounding_box.values, [0.0; 4]);
            for text in [view.title, view.creator, view.creation_date] {
                assert!(bytes(text).is_empty());
            }
            for decimal in [view.page_count, view.pages, view.language_level] {
                assert_eq!(
                    bytes(decimal),
                    if source.is_empty() {
                        b"".as_slice()
                    } else {
                        b"0"
                    }
                );
            }
            assert_eq!(view.epsf, 0);
            assert_eq!(postscript_rs_header_custom_count(header), 0);
            postscript_rs_header_free(header);
        }
    }
}

#[test]
fn dsc_header_rejects_error_results_and_handles_null() {
    unsafe {
        assert!(postscript_rs_header(ptr::null()).is_null());
        for source in [b")".as_slice(), b"\xff"] {
            let result = postscript_rs_tokenize(source.as_ptr(), source.len());
            assert_ne!(postscript_rs_result_status(result), PostscriptRsStatus::Ok);
            assert!(postscript_rs_header(result).is_null());
            postscript_rs_result_free(result);
        }
        let view = postscript_rs_header_view(ptr::null());
        for bbox in [view.bounding_box, view.hires_bounding_box] {
            assert_eq!(bbox.present, 0);
            assert_eq!(bbox.values, [0.0; 4]);
        }
        for text in [
            view.title,
            view.creator,
            view.creation_date,
            view.page_count,
            view.pages,
            view.language_level,
        ] {
            assert!(bytes(text).is_empty());
        }
        assert_eq!(view.epsf, 0);
        assert_eq!(postscript_rs_header_custom_count(ptr::null()), 0);
        assert!(bytes(postscript_rs_header_custom(ptr::null(), 0)).is_empty());
        postscript_rs_header_free(ptr::null_mut());
    }
}

#[test]
fn c_header_declares_dsc_extraction_and_accessors() {
    let header = include_str!("../include/postscript_rs.h");
    for symbol in [
        "postscript_rs_header(",
        "postscript_rs_header_view(",
        "postscript_rs_header_custom_count(",
        "postscript_rs_header_custom(",
        "postscript_rs_header_free(",
    ] {
        assert!(
            header.contains(symbol),
            "missing C ABI declaration: {symbol}"
        );
    }
}

#[test]
fn checked_in_header_matches_cbindgen() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let config = cbindgen::Config::from_file(root.join("cbindgen.toml")).unwrap();
    let bindings = cbindgen::Builder::new()
        .with_crate(root)
        .with_config(config)
        .generate()
        .expect("generate the C ABI header");
    let mut generated = Vec::new();
    bindings.write(&mut generated);
    let checked_in = std::fs::read(root.join("include/postscript_rs.h")).unwrap();
    // Git may check out text files with CRLF on Windows.
    assert_eq!(
        String::from_utf8(checked_in).unwrap().replace("\r\n", "\n"),
        String::from_utf8(generated).unwrap().replace("\r\n", "\n"),
        "regenerate using the command in cbindgen.toml"
    );
}
