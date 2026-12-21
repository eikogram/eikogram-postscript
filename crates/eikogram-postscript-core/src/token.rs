/// Token kinds from Ruby's lexer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    Number,
    Operator,
    Name,
    ArrayOpen,
    ArrayClose,
    ProcOpen,
    ProcClose,
    DictOpen,
    DictClose,
    /// Decoded bytes of a parenthesized string.
    String,
    /// Hex digits in their original case, with whitespace removed.
    HexString,
    /// DSC line text without its opening percent signs or trailing line ending.
    Dsc,
}

/// A token matching Ruby's `Postscript::Model::Token`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Token {
    pub kind: TokenKind,
    /// Original bytes for numbers/operators/delimiters; names omit their
    /// prefix, as in Ruby.
    pub value: Vec<u8>,
    /// One-based source line; only LF advances the line.
    pub line: usize,
    /// One-based source column of the token's first byte.
    pub column: usize,
    /// True for a name introduced by `/` or `\`.
    pub literal: bool,
}

impl Token {
    pub fn position(&self) -> (usize, usize) {
        (self.line, self.column)
    }
}

#[cfg(test)]
mod tests {
    use super::TokenKind;

    #[test]
    fn core_token_kinds_cover_names_numbers_and_delimiters() {
        let tokens =
            crate::tokenize("1 add /name [] {} << >> (text) <ab>\n%%Title: test\n").unwrap();
        let kinds: Vec<_> = tokens
            .iter()
            .map(|token| match token.kind {
                TokenKind::Number => "number",
                TokenKind::Operator => "operator",
                TokenKind::Name => "name",
                TokenKind::ArrayOpen => "array open",
                TokenKind::ArrayClose => "array close",
                TokenKind::ProcOpen => "procedure open",
                TokenKind::ProcClose => "procedure close",
                TokenKind::DictOpen => "dictionary open",
                TokenKind::DictClose => "dictionary close",
                TokenKind::String => "string",
                TokenKind::HexString => "hex string",
                TokenKind::Dsc => "DSC",
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "number",
                "operator",
                "name",
                "array open",
                "array close",
                "procedure open",
                "procedure close",
                "dictionary open",
                "dictionary close",
                "string",
                "hex string",
                "DSC",
            ]
        );
    }
}
