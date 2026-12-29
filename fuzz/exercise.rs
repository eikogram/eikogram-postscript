use eikogram_postscript_core::{lexer::tokenize_program, tokenize, LexError, Token};

pub fn exercise(bytes: &[u8], check: impl Fn(Result<Vec<Token>, LexError>)) {
    if let Ok(tokens) = tokenize_program(bytes) {
        check(Ok(tokens));
    }
    if let Ok(source) = std::str::from_utf8(bytes) {
        check(tokenize(source));
    }
    check(tokenize(&String::from_utf8_lossy(bytes)));
}
