//! Inline file reads in executable PostScript. The standalone tokenizer has
//! no execution context and deliberately retains the Ruby token stream.

use super::{whitespace, LexError, Lexer, StringSyntax, Token, TokenKind};

/// Tokenize UTF-8 program text interleaved with inline currentfile data.
/// The file operators remain in the stream, but bytes read by them do not.
/// Recognizes direct reads and image dictionaries with a direct ASCII85
/// data source. Procedure bodies are scanned without executing file operators.
///
/// # Errors
///
/// Returns a lexical error for invalid program text or incomplete inline data.
pub fn tokenize_program(source: &[u8]) -> Result<Vec<Token>, LexError> {
    let mut lexer = Lexer::new(source);
    let mut depth = 0usize;
    let mut marks = Vec::new();
    let mut image_source = false;
    let mut text_start = 0;
    while let Some((token, operands)) = lexer.scan_next(StringSyntax::PostScript)? {
        if token.kind == TokenKind::Dsc {
            continue;
        }
        // Only an immediately consumed dictionary supplies the image source.
        let from_dictionary = std::mem::take(&mut image_source);
        if depth == 0 {
            if let Some(Mark::Dictionary(entries)) = marks.last_mut() {
                entries.observe(token, operands);
            }
        }
        match token.kind {
            TokenKind::ProcOpen => depth = depth.saturating_add(1),
            TokenKind::ProcClose => depth = depth.saturating_sub(1),
            _ if depth != 0 => {}
            TokenKind::DictOpen => marks.push(Mark::Dictionary(Dictionary::default())),
            TokenKind::ArrayOpen => marks.push(Mark::Array),
            TokenKind::ArrayClose => {
                marks.pop();
            }
            TokenKind::DictClose => {
                if let Some(Mark::Dictionary(entries)) = marks.pop() {
                    image_source = entries.has_ascii85_source();
                }
            }
            TokenKind::Operator => {
                if let Some(read) = inline_read(&token.value, operands, from_dictionary)? {
                    lexer.validate_text(text_start)?;
                    lexer.consume_data(read)?;
                    text_start = lexer.offset;
                }
            }
            _ => {}
        }
    }
    lexer.validate_text(text_start)?;
    Ok(lexer.tokens)
}

enum Mark {
    Dictionary(Dictionary),
    Array,
}

#[derive(Default)]
struct Dictionary {
    operands: Vec<DictionaryOperand>,
}

enum DictionaryOperand {
    DataSource,
    Ascii85File,
    Other,
}

impl Dictionary {
    // Only the opener of a composite reaches its parent dictionary. A filter
    // consumes its file and name, leaving one file in their place.
    fn observe(&mut self, token: &Token, preceding_tokens: &[Token]) {
        let operand = match word(token) {
            (TokenKind::DictClose | TokenKind::ArrayClose | TokenKind::ProcClose, _) => return,
            (TokenKind::Name, b"DataSource") => DictionaryOperand::DataSource,
            (TokenKind::Operator, b"filter") => {
                self.operands.pop();
                let source = self.operands.pop();
                if matches!(source, Some(DictionaryOperand::Ascii85File))
                    || ascii85_filter(&mut preceding(preceding_tokens))
                {
                    DictionaryOperand::Ascii85File
                } else {
                    DictionaryOperand::Other
                }
            }
            _ => DictionaryOperand::Other,
        };
        self.operands.push(operand);
    }

    fn has_ascii85_source(&self) -> bool {
        // The last DataSource key wins. A name in a value slot is just data.
        self.operands
            .chunks_exact(2)
            .rev()
            .find_map(|pair| match pair {
                [DictionaryOperand::DataSource, value] => {
                    Some(matches!(value, DictionaryOperand::Ascii85File))
                }
                _ => None,
            })
            .unwrap_or(false)
    }
}

enum Read {
    Binary(usize),
    Ascii85,
}

fn word(token: &Token) -> (TokenKind, &[u8]) {
    (token.kind, &token.value)
}

fn preceding(operands: &[Token]) -> impl Iterator<Item = &Token> {
    operands.iter().rev().filter(|t| t.kind != TokenKind::Dsc)
}

fn ascii85_filter<'a>(previous: &mut impl Iterator<Item = &'a Token>) -> bool {
    previous.next().map(word) == Some((TokenKind::Name, b"ASCII85Decode"))
        && previous.next().map(word) == Some((TokenKind::Operator, b"currentfile"))
}

// Inspect only the immediate operands of a consumer. In particular, creating
// a filter or mentioning currentfile in a literal does not start a read.
fn inline_read(
    consumer: &[u8],
    operands: &[Token],
    from_dictionary: bool,
) -> Result<Option<Read>, LexError> {
    let mut previous = preceding(operands);
    let count = match consumer {
        b"readstring" => match previous.next().map(word) {
            Some((TokenKind::String, bytes)) => Some(Ok(bytes.len())),
            Some((TokenKind::HexString, digits)) => Some(Ok(digits.len().div_ceil(2))),
            Some((TokenKind::Operator, b"string")) => {
                let Some(length) = previous.next().filter(|t| t.kind == TokenKind::Number) else {
                    return Ok(None);
                };
                Some(string_length(length))
            }
            _ => return Ok(None),
        },
        b"image" | b"imagemask" if from_dictionary => return Ok(Some(Read::Ascii85)),
        b"flushfile" | b"image" | b"imagemask" => None,
        _ => return Ok(None),
    };
    let filtered = match previous.next().map(word) {
        Some((TokenKind::Operator, b"currentfile")) => false,
        Some((TokenKind::Operator, b"filter")) if ascii85_filter(&mut previous) => true,
        _ => return Ok(None),
    };
    // Only enforce a literal length for a recognized currentfile read.
    let count = count.transpose()?;
    if count == Some(0) {
        Ok(None)
    } else if filtered {
        Ok(Some(Read::Ascii85))
    } else {
        Ok(count.map(Read::Binary))
    }
}

fn string_length(token: &Token) -> Result<usize, LexError> {
    std::str::from_utf8(&token.value)
        .ok()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| LexError::new("invalid inline readstring length", token.position()))
}

impl Lexer<'_> {
    fn validate_text(&self, start: usize) -> Result<(), LexError> {
        let text = self.source.get(start..self.offset).unwrap_or_default();
        std::str::from_utf8(text).map_err(|error| {
            let offset = start.saturating_add(error.valid_up_to());
            let mut cursor = Lexer::new(self.source);
            for _ in 0..offset {
                cursor.advance();
            }
            LexError::new("invalid UTF-8 in PostScript program", cursor.position())
        })?;
        Ok(())
    }

    fn consume_data(&mut self, read: Read) -> Result<(), LexError> {
        // The scanner consumes just the operator's separator (CRLF is one
        // line ending). Any further whitespace belongs to the file.
        if self.peek() == Some(b'\r') {
            self.advance();
            if self.peek() == Some(b'\n') {
                self.advance();
            }
        } else if self.peek().is_some_and(whitespace) {
            self.advance();
        }
        match read {
            Read::Binary(count) => {
                if count > self.source.len().saturating_sub(self.offset) {
                    return Err(self.error("truncated inline readstring data", self.position()));
                }
                for _ in 0..count {
                    self.advance();
                }
                Ok(())
            }
            Read::Ascii85 => self.consume_ascii85(),
        }
    }

    fn consume_ascii85(&mut self) -> Result<(), LexError> {
        let start = self.position();
        while let Some(byte) = self.peek() {
            match byte {
                b'~' if self.source.get(self.offset.saturating_add(1)) == Some(&b'>') => {
                    self.advance();
                    self.advance();
                    return Ok(());
                }
                b'!'..=b'u' | b'z' => self.advance(),
                b if whitespace(b) => self.advance(),
                _ => return Err(self.error("invalid inline ASCII85 data", self.position())),
            }
        }
        Err(self.error("unterminated inline ASCII85 data", start))
    }
}
