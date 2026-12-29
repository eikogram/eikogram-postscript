//! The PostScript lexer, following the Ruby gem's `Lexer` rules.

use crate::token::{Token, TokenKind};

/// Machine-readable classification of a lexer failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LexErrorKind {
    /// Malformed PostScript source.
    Syntax,
    /// Reading the inline data would require evaluating the program.
    UnknownInlineLength,
    /// The inline data ended early or contained an invalid hex digit.
    InvalidInlineData,
}

/// A lexer failure and its one-based (line, byte column) position.
///
/// Fields may be added in a minor release; build one with [`LexError::new`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
#[non_exhaustive]
pub struct LexError {
    /// The category of the failure.
    pub kind: LexErrorKind,
    /// The diagnostic for this input.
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
    tokenize_bytes(source.as_bytes())
}

/// Tokenize byte-oriented PostScript, including non-UTF-8 inline data.
/// Inline payloads are consumed without emitting tokens for their contents.
pub fn tokenize_bytes(source: &[u8]) -> Result<Vec<Token>, LexError> {
    Lexer {
        source,
        offset: 0,
        line: 1,
        column: 1,
        tokens: Vec::new(),
        procedure_depth: 0,
        currentfile: None,
    }
    .tokenize()
}

struct Lexer<'a> {
    source: &'a [u8],
    offset: usize,
    line: usize,
    column: usize,
    tokens: Vec<Token>,
    procedure_depth: usize,
    /// First operand after an executable currentfile, if one is pending.
    currentfile: Option<usize>,
}

impl Lexer<'_> {
    fn tokenize(mut self) -> Result<Vec<Token>, LexError> {
        while let Some(byte) = self.peek() {
            match byte {
                byte if whitespace(byte) => {
                    self.advance();
                }
                b'%' => self.scan_comment(),
                b'(' => self.scan_string()?,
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
                b'{' => {
                    self.procedure_depth = self.procedure_depth.saturating_add(1);
                    self.emit_delimiter(TokenKind::ProcOpen, 1);
                }
                b'}' => {
                    self.procedure_depth = self.procedure_depth.saturating_sub(1);
                    self.emit_delimiter(TokenKind::ProcClose, 1);
                }
                b'/' | b'\\' => self.scan_word(true)?,
                _ => self.scan_word(false)?,
            }
        }
        Ok(self.tokens)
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

    fn scan_word(&mut self, literal: bool) -> Result<(), LexError> {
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
        // A procedure definition does not read from the input stream.
        if kind == TokenKind::Operator && self.procedure_depth == 0 {
            self.inline_data(value, position)?;
        }
        Ok(())
    }

    /// Only a consumer starts a read. In particular, constructing a filter
    /// and storing it with def does not consume the following source.
    fn inline_data(&mut self, operator: &[u8], position: (usize, usize)) -> Result<(), LexError> {
        if operator == b"currentfile" {
            self.currentfile = Some(self.tokens.len());
            return Ok(());
        }
        let Some(start) = self.currentfile else {
            return Ok(());
        };
        match operator {
            b"pop" | b"def" | b"closefile" | b"showpage" => {
                self.currentfile = None;
                return Ok(());
            }
            b"readstring" | b"readhexstring" | b"image" | b"imagemask" | b"colorimage" => {}
            _ => return Ok(()),
        }
        self.currentfile = None;
        let mut args = self.tokens.get(start..).unwrap_or_default().iter();
        args.next_back(); // Exclude the consumer itself.
        let mut args = args
            .filter(|t| t.kind != TokenKind::Dsc)
            .map(|t| (t.kind, t.value.as_slice()));
        // The first decoder frames the source bytes, even in a filter chain.
        let length = match (args.next(), args.next(), args.next()) {
            (
                Some((TokenKind::Name, b"ASCII85Decode")),
                Some((TokenKind::Operator, b"filter")),
                _,
            ) => return self.skip_encoded(b"~>"),
            (
                Some((TokenKind::Name, b"ASCIIHexDecode")),
                Some((TokenKind::Operator, b"filter")),
                _,
            ) => return self.skip_encoded(b">"),
            (Some((TokenKind::Number, n)), Some((TokenKind::Operator, b"string")), None) => {
                std::str::from_utf8(n)
                    .ok()
                    .and_then(|s| s.parse::<usize>().ok())
            }
            (Some((TokenKind::String, s)), None, None) => Some(s.len()),
            (Some((TokenKind::HexString, s)), None, None) => Some(s.len().div_ceil(2)),
            _ => None,
        };
        match (operator, length) {
            (b"readstring", Some(n)) => self.skip_bytes(n, false),
            (b"readhexstring", Some(n)) => self.skip_bytes(n, true),
            _ => Err(LexError {
                kind: LexErrorKind::UnknownInlineLength,
                message: format!(
                    "cannot determine inline currentfile data length for {}",
                    String::from_utf8_lossy(operator)
                ),
                source_position: position,
            }),
        }
    }

    fn skip_encoded(&mut self, terminator: &[u8]) -> Result<(), LexError> {
        while self.peek().is_some() {
            self.advance();
            if self
                .source
                .get(..self.offset)
                .is_some_and(|read| read.ends_with(terminator))
            {
                return Ok(());
            }
        }
        Err(self.data_error(format!(
            "unterminated inline data, expected '{}'",
            String::from_utf8_lossy(terminator)
        )))
    }

    fn skip_bytes(&mut self, length: usize, hex: bool) -> Result<(), LexError> {
        // The scanner consumes one word separator (CRLF counts as one).
        // Further whitespace is part of a binary string.
        if let Some(separator) = self.peek().filter(|&byte| whitespace(byte)) {
            self.advance();
            if separator == b'\r' && self.peek() == Some(b'\n') {
                self.advance();
            }
        }
        for _ in 0..length {
            if hex {
                self.skip_hex_digit()?;
                self.skip_hex_digit()?;
            } else if self.peek().is_some() {
                self.advance();
            } else {
                return Err(self.data_error("truncated inline readstring data"));
            }
        }
        Ok(())
    }

    fn skip_hex_digit(&mut self) -> Result<(), LexError> {
        while self.peek().is_some_and(whitespace) {
            self.advance();
        }
        match self.peek() {
            Some(byte) if byte.is_ascii_hexdigit() => {
                self.advance();
                Ok(())
            }
            Some(_) => Err(self.data_error("invalid hex digit in inline readhexstring data")),
            None => Err(self.data_error("truncated inline readhexstring data")),
        }
    }

    fn data_error(&self, message: impl Into<String>) -> LexError {
        LexError {
            kind: LexErrorKind::InvalidInlineData,
            message: message.into(),
            source_position: self.position(),
        }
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

    fn scan_string(&mut self) -> Result<(), LexError> {
        let position = self.position();
        self.advance();
        // Match Ruby's outer loop: a lone opening byte at EOF emits nothing.
        if self.peek().is_none() {
            return Ok(());
        }
        let mut depth = 1_usize;
        let mut value = Vec::new();
        while let Some(byte) = self.peek() {
            self.advance();
            match byte {
                b'\\' => {
                    if let Some(escaped) = self.peek() {
                        self.advance();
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
    fn binary_reads_count_bytes_including_leading_whitespace_and_line_breaks() {
        let tokens = tokenize_bytes(b"currentfile 6 string readstring\r\n \xff\n}\0>}").unwrap();
        assert_eq!(tokens.len(), 5);
        assert_eq!(tokens[4], token(ProcClose, b"}", 3, 4));
        let tokens = tokenize("currentfile (ab) readstring %}showpage").unwrap();
        assert_eq!(tokens[3].value, b"showpage");
    }

    #[test]
    fn hex_reads_count_pairs_across_whitespace_and_leave_the_next_token() {
        let tokens = tokenize("currentfile 2 string readhexstring\n7D 7\nbshowpage").unwrap();
        assert_eq!(tokens.len(), 5);
        assert_eq!(tokens[4], token(Operator, b"showpage", 3, 2));
        let tokens = tokenize("currentfile <0> readhexstring 7D}").unwrap();
        assert_eq!(tokens[3].kind, ProcClose);
    }

    #[test]
    fn filters_consume_through_their_own_end_marker() {
        let tokens = tokenize(
            "currentfile /ASCII85Decode filter /FlateDecode filter image\n%>()!\n!!!!!~>}",
        )
        .unwrap();
        assert_eq!(tokens.len(), 7);
        assert_eq!(tokens[6], token(ProcClose, b"}", 3, 8));
        let tokens = tokenize("currentfile /ASCIIHexDecode filter image\n7d>showpage").unwrap();
        assert_eq!(tokens[4], token(Operator, b"showpage", 2, 4));
    }

    #[test]
    fn names_comments_and_unexecuted_procedures_do_not_start_reads() {
        for source in [
            "/currentfile 1 string readstring\n}",
            "% currentfile\n1 string readstring\n}",
            "(currentfile) 1 string readstring\n}",
            "/p { currentfile 1 string readstring } def\n}",
            "/f currentfile /ASCII85Decode filter def\n}",
        ] {
            assert_eq!(
                tokenize(source).unwrap().last().unwrap().kind,
                ProcClose,
                "{source}"
            );
        }
    }

    #[test]
    fn unknown_lengths_are_never_inferred_from_nearby_numbers_or_bindings() {
        for source in [
            "/buf 3 string def currentfile buf readstring\n}}}",
            "currentfile 1 2 add string readhexstring\n7d",
            "currentfile -1 string readstring",
            "currentfile 1.5 string readstring",
            "currentfile 999999999999999999999999 string readstring",
            "currentfile /FlateDecode filter image\n}",
        ] {
            assert_eq!(
                tokenize(source).unwrap_err().kind,
                LexErrorKind::UnknownInlineLength,
                "{source}"
            );
        }
    }

    #[test]
    fn truncated_and_invalid_data_fail_at_the_offending_byte_or_eof() {
        for source in [
            "currentfile 2 string readstring\n}",
            "currentfile 1 string readhexstring\n7",
            "currentfile 1 string readhexstring\n7g",
            "currentfile /ASCII85Decode filter image\n!",
        ] {
            let error = tokenize(source).unwrap_err();
            assert_eq!(error.kind, LexErrorKind::InvalidInlineData);
            assert_eq!(error.source_position, (2, 2), "{source}");
        }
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
