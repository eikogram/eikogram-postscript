use eikogram_postscript_ffi::{
    postscript_rs_error, postscript_rs_header, postscript_rs_header_custom,
    postscript_rs_header_custom_count, postscript_rs_header_free, postscript_rs_header_view,
    postscript_rs_result_free, postscript_rs_result_status, postscript_rs_token,
    postscript_rs_token_count, postscript_rs_tokenize, PostscriptRsBytes, PostscriptRsResult,
};

// Read every byte of a borrowed view so a bad pointer or length faults under
// the sanitizers instead of passing unnoticed.
fn touch(bytes: &PostscriptRsBytes) -> usize {
    if bytes.ptr.is_null() {
        assert_eq!(bytes.len, 0, "NULL view must be empty");
        return 0;
    }
    // SAFETY: the view is borrowed from a handle that is still live.
    let slice = unsafe { std::slice::from_raw_parts(bytes.ptr, bytes.len) };
    slice.iter().map(|&byte| usize::from(byte)).sum()
}

// Walk the C ABI the way a binding would, then free each handle exactly once.
pub fn exercise_ffi(bytes: &[u8]) {
    let ptr = if bytes.is_empty() {
        std::ptr::null()
    } else {
        bytes.as_ptr()
    };
    // SAFETY: ptr/len describe `bytes`, which outlives the call.
    let result: *mut PostscriptRsResult = unsafe { postscript_rs_tokenize(ptr, bytes.len()) };
    assert!(!result.is_null(), "tokenize must not panic");

    // SAFETY: `result` is live until postscript_rs_result_free below; every
    // borrowed view is read before that call.
    unsafe {
        let _ = postscript_rs_result_status(result);
        let count = postscript_rs_token_count(result);
        for index in 0..count {
            let token = postscript_rs_token(result, index);
            touch(&token.value);
        }
        for index in [count, count.wrapping_add(1), usize::MAX] {
            let token = postscript_rs_token(result, index);
            assert_eq!(token.value.len, 0, "out-of-range token must be empty");
        }
        touch(&postscript_rs_error(result).message);

        let header = postscript_rs_header(result);
        if !header.is_null() {
            let view = postscript_rs_header_view(header);
            for field in [
                &view.title,
                &view.creator,
                &view.creation_date,
                &view.page_count,
                &view.pages,
                &view.language_level,
            ] {
                touch(field);
            }
            let custom = postscript_rs_header_custom_count(header);
            for index in 0..custom {
                touch(&postscript_rs_header_custom(header, index));
            }
            for index in [custom, custom.wrapping_add(1), usize::MAX] {
                assert_eq!(postscript_rs_header_custom(header, index).len, 0);
            }
            postscript_rs_header_free(header);
        }
        postscript_rs_result_free(result);
    }
}
