//! The PostScript lexer, following the Ruby gem's `Lexer` rules.

use crate::token::{Token, TokenKind};

mod program;
pub use program::{tokenize_program, ProgramError};

/// Machine-readable classification of a lexer failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LexErrorKind {
    /// Malformed PostScript source, or inline data that ended early.
    Syntax,
    /// The extent of an inline `currentfile` read cannot be determined
    /// without evaluating the program.
    UnknownInlineLength,
}

/// Ruby's lexer message and its one-based (line, byte column) position.
///
/// Fields may be added in a minor release; build one with [`LexError::new`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
#[non_exhaustive]
pub struct LexError {
    /// The category of the failure.
    pub kind: LexErrorKind,
    /// The message Ruby's lexer raises for the same input.
    pub message: String,
    /// One-based `(line, byte column)` where the error was found.
    pub source_position: (usize, usize),
}

impl LexError {
    /// An error with the given message and one-based `(line, column)`.
    pub fn new(message: impl Into<String>, source_position: (usize, usize)) -> Self {
        Self {
            kind: LexErrorKind::Syntax,
            message: message.into(),
            source_position,
        }
    }
}

/// Tokenize PostScript using Ruby's lexer rules, retaining numeric spellings
/// and byte positions. String values may contain non-UTF-8 decoded bytes.
pub fn tokenize(source: &str) -> Result<Vec<Token>, LexError> {
    let mut lexer = Lexer::new(source.as_bytes());
    while lexer.scan_next()?.is_some() {}
    Ok(lexer.tokens)
}

/// Tokenize byte-oriented PostScript, including non-UTF-8 inline data.
/// Inline payloads are consumed without emitting tokens for their contents,
/// as [`tokenize_program`] does. A `currentfile` use whose extent cannot be
/// found lexically is a [`LexErrorKind::UnknownInlineLength`] error.
pub fn tokenize_bytes(source: &[u8]) -> Result<Vec<Token>, LexError> {
    tokenize_program(source).map_err(|error| match error {
        ProgramError::Lex(error) => error,
        ProgramError::UnsupportedInlineData(line, column) => {
            let mut error = LexError::new(
                "cannot determine inline currentfile data length",
                (line, column),
            );
            error.kind = LexErrorKind::UnknownInlineLength;
            error
        }
    })
}

#[derive(Clone, Copy, PartialEq)]
enum StringSyntax {
    Ruby,
    ReadBuffer,
}

struct Lexer<'a> {
    source: &'a [u8],
    offset: usize,
    line: usize,
    column: usize,
    tokens: Vec<Token>,
}

impl<'a> Lexer<'a> {
    fn new(source: &'a [u8]) -> Self {
        Self {
            source,
            offset: 0,
            line: 1,
            column: 1,
            tokens: Vec::new(),
        }
    }

    fn scan_next(&mut self) -> Result<Option<&Token>, LexError> {
        self.scan_token(StringSyntax::Ruby)
    }

    // Stop at the end of each token, before its separator. Keep DSC comments
    // in the stream for Header, but skip them when matching instructions.
    fn scan_token(&mut self, syntax: StringSyntax) -> Result<Option<&Token>, LexError> {
        while let Some(byte) = self.peek() {
            let count = self.tokens.len();
            match byte {
                byte if whitespace(byte) => {
                    self.advance();
                    continue;
                }
                b'%' => {
                    self.scan_comment();
                    continue;
                }
                b'(' => self.scan_string(syntax)?,
                b'<' if self.source.get(self.offset.saturating_add(1)) == Some(&b'<') => {
                    self.emit_delimiter(TokenKind::DictOpen, 2);
                }
                b'<' => self.scan_hexstring()?,
                b'>' if self.source.get(self.offset.saturating_add(1)) == Some(&b'>') => {
                    self.emit_delimiter(TokenKind::DictClose, 2);
                }
                // Ruby has no lone '>' token: it only closes a hex string or
                // forms '>>', so anywhere else it is a syntax error.
                b'>' => return Err(self.error("unexpected '>'", self.position())),
                b')' => {
                    return Err(
                        self.error("unbalanced ')' outside a string literal", self.position())
                    );
                }
                b'[' => self.emit_delimiter(TokenKind::ArrayOpen, 1),
                b']' => self.emit_delimiter(TokenKind::ArrayClose, 1),
                b'{' => self.emit_delimiter(TokenKind::ProcOpen, 1),
                b'}' => self.emit_delimiter(TokenKind::ProcClose, 1),
                b'/' | b'\\' => self.scan_word(true),
                _ => self.scan_word(false),
            }
            if self.tokens.len() != count {
                return Ok(self.tokens.last());
            }
        }
        Ok(None)
    }

    fn peek(&self) -> Option<u8> {
        self.source.get(self.offset).copied()
    }

    fn advance(&mut self) {
        let Some(byte) = self.peek() else { return };
        self.offset = self.offset.saturating_add(1);
        if byte == b'\n' {
            self.line = self.line.saturating_add(1);
            self.column = 1;
        } else {
            self.column = self.column.saturating_add(1);
        }
    }

    fn position(&self) -> (usize, usize) {
        (self.line, self.column)
    }

    fn error(&self, message: impl Into<String>, source_position: (usize, usize)) -> LexError {
        LexError::new(message, source_position)
    }

    fn emit(&mut self, kind: TokenKind, value: Vec<u8>, position: (usize, usize), literal: bool) {
        self.tokens.push(Token {
            kind,
            value,
            line: position.0,
            column: position.1,
            literal,
        });
    }

    fn emit_delimiter(&mut self, kind: TokenKind, length: usize) {
        let position = self.position();
        let start = self.offset;
        for _ in 0..length {
            self.advance();
        }
        self.emit(
            kind,
            self.source
                .get(start..self.offset)
                .unwrap_or_default()
                .to_vec(),
            position,
            false,
        );
    }

    fn scan_word(&mut self, literal: bool) {
        let position = self.position();
        if literal {
            self.advance();
        }
        let start = self.offset;
        while self.peek().is_some_and(|b| !whitespace(b) && !delimiter(b)) {
            self.advance();
        }
        let value = self.source.get(start..self.offset).unwrap_or_default();
        let kind = if literal {
            TokenKind::Name
        } else if number(value) {
            TokenKind::Number
        } else {
            TokenKind::Operator
        };
        self.emit(kind, value.to_vec(), position, literal);
    }

    fn scan_comment(&mut self) {
        self.advance();
        let dsc = self.peek() == Some(b'%');
        if dsc {
            self.advance();
        }
        // Ruby does not enter a body state if its prefix consumed EOF.
        if self.peek().is_none() {
            return;
        }
        let position = self.position();
        let start = self.offset;
        while self.peek().is_some_and(|b| b != b'\n') {
            self.advance();
        }
        if dsc {
            let value = self.source.get(start..self.offset).unwrap_or_default();
            let value = value.strip_suffix(b"\r").unwrap_or(value);
            self.emit(TokenKind::Dsc, value.to_vec(), position, false);
        }
    }

    fn scan_string(&mut self, syntax: StringSyntax) -> Result<(), LexError> {
        let position = self.position();
        self.advance();
        // Match Ruby's outer loop: a lone opening byte at EOF emits nothing.
        if self.peek().is_none() {
            return Ok(());
        }
        let mut depth = 1_usize;
        let mut value = Vec::new();
        while let Some(byte) = self.string_byte(syntax) {
            match byte {
                b'\\' => {
                    if let Some(escaped) = self.string_byte(syntax) {
                        if syntax == StringSyntax::ReadBuffer && escaped == b'\n' {
                            continue;
                        }
                        value.push(self.decode_escape(escaped));
                    }
                }
                b'(' => {
                    depth = depth.saturating_add(1);
                    value.push(byte);
                }
                b')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        self.emit(TokenKind::String, value, position, false);
                        return Ok(());
                    }
                    value.push(byte);
                }
                _ => value.push(byte),
            }
        }
        Err(self.error("unterminated string literal", position))
    }

    // For a read buffer, a physical CR, LF or CRLF counts as one byte,
    // or none after a backslash. Preserve Ruby's spelling everywhere else.
    fn string_byte(&mut self, syntax: StringSyntax) -> Option<u8> {
        let byte = self.peek()?;
        self.advance();
        if syntax == StringSyntax::ReadBuffer && byte == b'\r' {
            if self.peek() == Some(b'\n') {
                self.advance();
            }
            return Some(b'\n');
        }
        Some(byte)
    }

    fn decode_escape(&mut self, escaped: u8) -> u8 {
        match escaped {
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'b' => 8,
            b'f' => 12,
            b'0'..=b'7' => {
                let mut octal = escaped.saturating_sub(b'0');
                for _ in 0..2 {
                    let Some(digit @ b'0'..=b'7') = self.peek() else {
                        break;
                    };
                    self.advance();
                    octal = octal
                        .wrapping_mul(8)
                        .wrapping_add(digit.saturating_sub(b'0'));
                }
                octal
            }
            _ => escaped,
        }
    }

    fn scan_hexstring(&mut self) -> Result<(), LexError> {
        let position = self.position();
        self.advance();
        if self.peek().is_none() {
            return Ok(());
        }
        let mut value = Vec::new();
        while let Some(byte) = self.peek() {
            match byte {
                b'>' => {
                    self.advance();
                    self.emit(TokenKind::HexString, value, position, false);
                    return Ok(());
                }
                byte if byte.is_ascii_hexdigit() => {
                    self.advance();
                    value.push(byte);
                }
                b' ' | b'\t' | b'\n' | b'\r' | 12 => {
                    self.advance();
                }
                _ => {
                    let digit = ruby_inspect_byte(byte);
                    return Err(self.error(
                        format!("invalid hex digit {digit} in a hex string"),
                        self.position(),
                    ));
                }
            }
        }
        Err(self.error("unterminated hex string literal", position))
    }
}

// Ruby inspects byte.chr as a one-byte string, even for non-ASCII bytes.
fn ruby_inspect_byte(byte: u8) -> String {
    let escaped = match byte {
        7 => r"\a",
        8 => r"\b",
        11 => r"\v",
        27 => r"\e",
        b'"' => r#"\""#,
        b'\\' => r"\\",
        b' '..=b'~' => return format!("\"{}\"", char::from(byte)),
        _ => return format!("\"\\x{byte:02X}\""),
    };
    format!("\"{escaped}\"")
}

fn whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 12 | 11 | 0)
}

fn delimiter(byte: u8) -> bool {
    b"%()<>{}/[]".contains(&byte)
}

/// Ruby NUMBER_RE: [-+]?(digits '.' digits* | '.' digits | digits)([eE][-+]?digits)?
fn number(mut value: &[u8]) -> bool {
    if matches!(value.first(), Some(b'+' | b'-')) {
        value = value.get(1..).unwrap_or_default();
    }
    let integer = value.iter().take_while(|b| b.is_ascii_digit()).count();
    value = value.get(integer..).unwrap_or_default();
    let mut fraction = 0;
    if value.first() == Some(&b'.') {
        value = value.get(1..).unwrap_or_default();
        fraction = value.iter().take_while(|b| b.is_ascii_digit()).count();
        value = value.get(fraction..).unwrap_or_default();
    }
    if integer == 0 && fraction == 0 {
        return false;
    }
    if matches!(value.first(), Some(b'e' | b'E')) {
        value = value.get(1..).unwrap_or_default();
        if matches!(value.first(), Some(b'+' | b'-')) {
            value = value.get(1..).unwrap_or_default();
        }
        return !value.is_empty() && value.iter().all(u8::is_ascii_digit);
    }
    value.is_empty()
}

#[cfg(test)]
mod tests {
    use crate::{tokenize, tokenize_bytes, LexErrorKind, Token, TokenKind};
    use TokenKind::*;

    fn token(kind: TokenKind, value: &[u8], line: usize, column: usize) -> Token {
        Token {
            kind,
            value: value.to_vec(),
            line,
            column,
            literal: kind == Name,
        }
    }

    fn error(source: &str, message: &str, position: (usize, usize)) {
        let error = tokenize(source).unwrap_err();
        assert_eq!(error.message, message, "source: {source:?}");
        assert_eq!(error.to_string(), message);
        assert_eq!(error.source_position, position, "source: {source:?}");
    }

    #[test]
    fn tokenize_bytes_skips_binary_payloads_and_classifies_failures() {
        let tokens =
            tokenize_bytes(b"currentfile 6 string readstring pop\r\n \xff\n}\0>}").unwrap();
        assert_eq!(tokens.len(), 6);
        assert_eq!(tokens[5], token(ProcClose, b"}", 3, 4));
        let unknown = tokenize_bytes(b"currentfile size string readstring pop").unwrap_err();
        assert_eq!(unknown.kind, LexErrorKind::UnknownInlineLength);
        assert_eq!(unknown.source_position, (1, 1));
        let truncated = tokenize_bytes(b"currentfile 9 string readstring pop\nab").unwrap_err();
        assert_eq!(truncated.kind, LexErrorKind::Syntax);
    }

    #[test]
    fn nested_strings_keep_percent_and_decode_escapes() {
        assert_eq!(
            tokenize(r"(é (100% off) \(x\) \\ \n\r\t\b\f\q)show").unwrap(),
            vec![
                token(
                    String,
                    "é (100% off) (x) \\ \n\r\t\u{8}\u{c}q".as_bytes(),
                    1,
                    1
                ),
                token(Operator, b"show", 1, 38),
            ]
        );
        assert_eq!(
            tokenize("(a\\\nb)[]").unwrap(),
            vec![
                token(String, b"a\nb", 1, 1),
                token(ArrayOpen, b"[", 2, 3),
                token(ArrayClose, b"]", 2, 4),
            ]
        );
    }

    #[test]
    fn octal_escapes_consume_up_to_three_digits_and_wrap() {
        assert_eq!(
            tokenize(r"(\1\12\1234\400\777\78\89)").unwrap(),
            vec![token(String, b"\x01\nS4\0\xff\x07889", 1, 1)]
        );
    }

    #[test]
    fn hex_strings_keep_case_and_odd_digits_without_whitespace() {
        assert_eq!(
            tokenize("<< /x< 4f\n4B\t\r\x0c0><>>>").unwrap(),
            vec![
                token(DictOpen, b"<<", 1, 1),
                token(Name, b"x", 1, 4),
                token(HexString, b"4f4B0", 1, 6),
                token(HexString, b"", 2, 8),
                token(DictClose, b">>", 2, 10),
            ]
        );
    }

    #[test]
    fn invalid_hex_digits_use_ruby_byte_inspection_and_position() {
        for (source, inspected, position) in [
            ("<4g>", r#""g""#, (1, 3)),
            ("<a\n é>", r#""\xC3""#, (2, 2)),
            ("<\0>", r#""\x00""#, (1, 2)),
            ("<\x0b>", r#""\v""#, (1, 2)),
            ("<\x1b>", r#""\e""#, (1, 2)),
            ("<\">", r#""\"""#, (1, 2)),
            ("<\\>", r#""\\""#, (1, 2)),
        ] {
            error(
                source,
                &format!("invalid hex digit {inspected} in a hex string"),
                position,
            );
        }
    }

    #[test]
    fn skips_plain_comments_and_keeps_dsc_text_from_after_the_prefix() {
        assert_eq!(
            tokenize("%!PS\r skipped)\n[%%Title: é\r inside  \r\n]%%EOF").unwrap(),
            vec![
                token(ArrayOpen, b"[", 2, 1),
                token(Dsc, "Title: é\r inside  ".as_bytes(), 2, 4),
                token(ArrayClose, b"]", 3, 1),
                token(Dsc, b"EOF", 3, 4),
            ]
        );
        assert_eq!(tokenize("%%\n").unwrap(), vec![token(Dsc, b"", 1, 3)]);
        assert!(tokenize("% ordinary comment").unwrap().is_empty());
        assert!(tokenize("%%").unwrap().is_empty());
    }

    #[test]
    fn unterminated_literal_errors_point_to_the_opening_byte() {
        error("é (a\n(b)", "unterminated string literal", (1, 4));
        error("\n (a\\", "unterminated string literal", (2, 2));
        error("é <4f\n0", "unterminated hex string literal", (1, 4));
        // Ruby never enters a body state when the opener itself reaches EOF.
        assert!(tokenize("(").unwrap().is_empty());
        assert!(tokenize("<").unwrap().is_empty());
    }

    #[test]
    fn numbers_and_operators() {
        assert_eq!(
            tokenize("10 20 moveto").unwrap(),
            vec![
                token(Number, b"10", 1, 1),
                token(Number, b"20", 1, 4),
                token(Operator, b"moveto", 1, 7),
            ]
        );
    }

    #[test]
    fn number_re_preserves_spelling_without_float_conversion() {
        for value in [
            "0",
            "-0",
            "+1",
            "00123",
            "1.",
            ".5",
            "-.5",
            "+.5",
            "-2.75",
            "1e3",
            "1E-3",
            "+01.00e+003",
            "1.e2",
            ".1E+2",
            "1e999999",
            "9007199254740993",
            "999999999999999999999999999999999999999999999999999999999999",
        ] {
            assert_eq!(
                tokenize(value).unwrap(),
                vec![token(Number, value.as_bytes(), 1, 1)],
                "source: {value:?}"
            );
        }
    }

    #[test]
    fn incomplete_or_non_decimal_numbers_are_operators() {
        for value in [
            "+", "-", ".", "+.", "-.", "1e", "1e+", "1e-", "1e2x", "1.2.3", "1..", "--1", "1-2",
            "16#FF", "0x10", "NaN", "inf", "١", "１２", "true", "false", "null", "foo\\bar",
        ] {
            assert_eq!(
                tokenize(value).unwrap(),
                vec![token(Operator, value.as_bytes(), 1, 1)],
                "source: {value:?}"
            );
        }
    }

    #[test]
    fn literal_names() {
        assert_eq!(
            tokenize("/foo 5 def").unwrap(),
            vec![
                token(Name, b"foo", 1, 1),
                token(Number, b"5", 1, 6),
                token(Operator, b"def", 1, 8),
            ]
        );
        assert_eq!(
            tokenize("\\foo /123 //x / \\").unwrap(),
            vec![
                token(Name, b"foo", 1, 1),
                token(Name, b"123", 1, 6),
                token(Name, b"", 1, 11),
                token(Name, b"x", 1, 12),
                token(Name, b"", 1, 15),
                token(Name, b"", 1, 17),
            ]
        );
        assert_eq!(
            tokenize("/a\\b/x").unwrap(),
            vec![token(Name, b"a\\b", 1, 1), token(Name, b"x", 1, 5)]
        );
    }

    #[test]
    fn empty_and_whitespace_only_input() {
        for source in ["", " \t\n\r\x0c\x0b\0"] {
            assert!(tokenize(source).unwrap().is_empty());
        }
    }

    #[test]
    fn every_ruby_whitespace_byte_separates_words_and_names() {
        for separator in [b' ', b'\t', b'\n', b'\r', 12, 11, 0] {
            let source = format!("/a{}1{}add", char::from(separator), char::from(separator));
            let positions = if separator == b'\n' {
                [(1, 1), (2, 1), (3, 1)]
            } else {
                [(1, 1), (1, 4), (1, 6)]
            };
            let tokens = tokenize(&source).unwrap();
            assert_eq!(
                tokens,
                vec![
                    token(Name, b"a", positions[0].0, positions[0].1),
                    token(Number, b"1", positions[1].0, positions[1].1),
                    token(Operator, b"add", positions[2].0, positions[2].1),
                ]
            );
        }
        assert_eq!(
            tokenize("a\u{a0}b").unwrap(),
            vec![token(Operator, "a\u{a0}b".as_bytes(), 1, 1)]
        );
    }

    #[test]
    fn dictionary_brackets() {
        assert_eq!(
            tokenize("<< /A 1 /B 2 >>").unwrap(),
            vec![
                token(DictOpen, b"<<", 1, 1),
                token(Name, b"A", 1, 4),
                token(Number, b"1", 1, 7),
                token(Name, b"B", 1, 9),
                token(Number, b"2", 1, 12),
                token(DictClose, b">>", 1, 14),
            ]
        );
    }

    #[test]
    fn adjacent_delimiters_and_words_start_at_opening_byte() {
        assert_eq!(
            tokenize("{1}[2]<<>>name").unwrap(),
            vec![
                token(ProcOpen, b"{", 1, 1),
                token(Number, b"1", 1, 2),
                token(ProcClose, b"}", 1, 3),
                token(ArrayOpen, b"[", 1, 4),
                token(Number, b"2", 1, 5),
                token(ArrayClose, b"]", 1, 6),
                token(DictOpen, b"<<", 1, 7),
                token(DictClose, b">>", 1, 9),
                token(Operator, b"name", 1, 11),
            ]
        );
    }

    #[test]
    fn names_stop_at_delimiters_without_consuming_them() {
        assert_eq!(
            tokenize("/a[/b]{/c}<</d>>/e\n/f").unwrap(),
            vec![
                token(Name, b"a", 1, 1),
                token(ArrayOpen, b"[", 1, 3),
                token(Name, b"b", 1, 4),
                token(ArrayClose, b"]", 1, 6),
                token(ProcOpen, b"{", 1, 7),
                token(Name, b"c", 1, 8),
                token(ProcClose, b"}", 1, 10),
                token(DictOpen, b"<<", 1, 11),
                token(Name, b"d", 1, 13),
                token(DictClose, b">>", 1, 15),
                token(Name, b"e", 1, 17),
                token(Name, b"f", 2, 1),
            ]
        );
        error("/x)", "unbalanced ')' outside a string literal", (1, 3));
        error("/x>", "unexpected '>'", (1, 3));
    }

    #[test]
    fn byte_columns_across_lf_and_crlf_lines() {
        assert_eq!(
            tokenize("/é{}\r\n[]\n/é<<\n>>").unwrap(),
            vec![
                token(Name, "é".as_bytes(), 1, 1),
                token(ProcOpen, b"{", 1, 4),
                token(ProcClose, b"}", 1, 5),
                token(ArrayOpen, b"[", 2, 1),
                token(ArrayClose, b"]", 2, 2),
                token(Name, "é".as_bytes(), 3, 1),
                token(DictOpen, b"<<", 3, 4),
                token(DictClose, b">>", 4, 1),
            ]
        );
        let tokens = tokenize("é /名\rfoo\r\n\tbar").unwrap();
        assert_eq!(
            tokens,
            vec![
                token(Operator, "é".as_bytes(), 1, 1),
                token(Name, "名".as_bytes(), 1, 4),
                token(Operator, b"foo", 1, 9),
                token(Operator, b"bar", 2, 2),
            ]
        );
        assert_eq!(tokens[1].position(), (1, 4));
    }

    #[test]
    fn rejects_unbalanced_parentheses_at_their_source_position() {
        error(
            "1 2\n  ) add",
            "unbalanced ')' outside a string literal",
            (2, 3),
        );
        error(")", "unbalanced ')' outside a string literal", (1, 1));
        error("é)", "unbalanced ')' outside a string literal", (1, 3));
    }

    #[test]
    fn stray_greater_than_raises_ruby_error_without_affecting_dictionary_closes() {
        error("1 > 2", "unexpected '>'", (1, 3));
        error(">", "unexpected '>'", (1, 1));
        error(">>>", "unexpected '>'", (1, 3));
        error("é\n <4f> >", "unexpected '>'", (2, 7));
        assert_eq!(
            tokenize(">>>>").unwrap(),
            vec![token(DictClose, b">>", 1, 1), token(DictClose, b">>", 1, 3),]
        );
    }
}
