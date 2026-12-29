//! File reads are meaningful only in executable code. Keep the standalone
//! Ruby-compatible tokenizer independent of these program-level rules.

use super::{whitespace, LexError, Lexer, StringSyntax, Token, TokenKind};

mod procedures;
use procedures::{Body, Operand, Procedures};

type Position = (usize, usize);

/// Failure to separate program text from an inline payload.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProgramError {
    /// Invalid program text or incomplete payload.
    #[error(transparent)]
    Lex(#[from] LexError),
    /// An unrecognized use of currentfile, at its one-based line and byte column.
    #[error("unsupported inline data at line {0}, column {1}")]
    UnsupportedInlineData(usize, usize),
}

fn unsupported((line, column): Position) -> ProgramError {
    ProgramError::UnsupportedInlineData(line, column)
}

/// Tokenize UTF-8 program text, omitting the payloads of literal or decimal
/// sized currentfile reads followed by pop, and ASCII85 image dictionaries
/// with an optional FlateDecode filter. File operators remain in the stream.
///
/// # Errors
///
/// Returns [ProgramError] for unsupported file expressions, malformed input
/// or a truncated read.
pub fn tokenize_program(source: &[u8]) -> Result<Vec<Token>, ProgramError> {
    let mut lexer = Lexer::new(source);
    let mut text_start = 0;
    let mut procedures = Procedures::default();
    let mut marks: Vec<Frame> = Vec::new();
    while lexer.scan_next()?.is_some() {
        let Some(token) = lexer.tokens.last() else {
            break;
        };
        let position = token.position();
        match (token.kind, token.value.as_slice(), marks.last_mut()) {
            (TokenKind::ProcOpen, _, parent) => {
                let body = procedures.scan_body(&mut lexer)?;
                procedures.push_source(Some(body));
                if let Some(parent) = parent {
                    parent.composite(Some(body), &mut procedures, &lexer.tokens);
                }
            }
            (TokenKind::Operator, b"currentfile", Some(dict)) if dict.slot == Slot::Source => {
                lexer.require(TokenKind::Name, b"ASCII85Decode", position)?;
                lexer.require(TokenKind::Operator, b"filter", position)?;
                dict.inline = Some(position);
                dict.slot = Slot::AfterAscii85;
            }
            (TokenKind::Name, b"FlateDecode", Some(dict)) if dict.slot == Slot::AfterAscii85 => {
                lexer.require(
                    TokenKind::Operator,
                    b"filter",
                    dict.inline.unwrap_or(position),
                )?;
                dict.slot = Slot::Key;
            }
            (TokenKind::Operator, b"currentfile", parent) => {
                procedures.operands.clear();
                let data = lexer.read_instruction(position)?;
                lexer.consume_data(data, &mut text_start)?;
                if let Some(parent) = parent {
                    parent.slot = Slot::Invalid;
                }
            }
            (TokenKind::DictOpen | TokenKind::ArrayOpen, _, _) => {
                marks.push(Frame {
                    below: std::mem::take(&mut procedures.operands),
                    slot: if token.kind == TokenKind::DictOpen {
                        Slot::Key
                    } else {
                        Slot::Array
                    },
                    inline: None,
                    procedure: None,
                });
            }
            (TokenKind::DictClose | TokenKind::ArrayClose, _, _) => {
                let Some(closed) = marks.pop() else { continue };
                let dictionary = (token.kind == TokenKind::DictClose
                    && closed.inline.is_none()
                    && closed.procedure.is_none())
                .then(|| procedures.close_dictionary(lexer.tokens.len()));
                procedures.operands = closed.below;
                if let Some(at) = closed.inline {
                    if token.kind != TokenKind::DictClose
                        || !matches!(closed.slot, Slot::Key | Slot::AfterAscii85)
                    {
                        return Err(unsupported(at));
                    }
                    if !matches!(
                        lexer.word(TokenKind::Operator, at)?,
                        b"image" | b"imagemask"
                    ) {
                        return Err(unsupported(at));
                    }
                    lexer.consume_data(Data::Ascii85, &mut text_start)?;
                    continue;
                }
                if let Some(dictionary) = dictionary {
                    procedures.operands.push(dictionary);
                } else {
                    procedures.push_source(closed.procedure);
                }
                if let Some(parent) = marks.last_mut() {
                    parent.composite(closed.procedure, &mut procedures, &lexer.tokens);
                }
            }
            (_, _, parent) => {
                let loaded = procedures.observe(token, &lexer.tokens)?;
                if let Some(parent) = parent {
                    if loaded.is_some() && matches!(parent.slot, Slot::SourceName | Slot::Array) {
                        parent.composite(loaded, &mut procedures, &lexer.tokens);
                    } else {
                        parent.observe(token)?;
                    }
                }
            }
        }
    }
    if let Some(at) = marks.iter().find_map(|frame| frame.inline) {
        return Err(unsupported(at));
    }
    lexer.validate_text(text_start)?;
    Ok(lexer.tokens)
}

// A nested composite occupies one value slot. Never infer a source from
// /DataSource in a value slot, an array, or a computed dictionary.
struct Frame {
    below: Vec<Operand>,
    slot: Slot,
    inline: Option<Position>,
    procedure: Option<Body>,
}

#[derive(PartialEq)]
enum Slot {
    Key,
    Value,
    Source,
    SourceName,
    AfterAscii85,
    Array,
    Invalid,
}

impl Frame {
    fn composite(&mut self, body: Option<Body>, procedures: &mut Procedures, tokens: &[Token]) {
        if matches!(self.slot, Slot::Source | Slot::SourceName | Slot::Array)
            && self.procedure.is_none()
        {
            self.procedure = body.filter(|body| procedures.reads_file(*body, tokens));
        }
        self.value();
    }

    fn value(&mut self) {
        self.slot = match self.slot {
            Slot::Value => Slot::Key,
            Slot::Array => Slot::Array,
            _ => Slot::Invalid,
        };
    }

    fn observe(&mut self, token: &Token) -> Result<(), ProgramError> {
        match (token.kind, token.value.as_slice()) {
            _ if self.slot == Slot::Array => return Ok(()),
            (TokenKind::Name, _) if self.slot == Slot::Source => self.slot = Slot::SourceName,
            (TokenKind::Name, name) if matches!(self.slot, Slot::Key | Slot::AfterAscii85) => {
                self.slot = match name {
                    b"DataSource" if self.inline.is_none() => Slot::Source,
                    b"DataSource" => Slot::Invalid,
                    _ => Slot::Value,
                };
            }
            (TokenKind::Operator, b"true" | b"false" | b"null") => self.value(),
            (TokenKind::Operator, _) => self.slot = Slot::Invalid,
            _ => self.value(),
        }
        if let (Slot::Invalid, Some(at)) = (&self.slot, self.inline) {
            return Err(unsupported(at));
        }
        Ok(())
    }
}

enum Data {
    Binary(usize),
    Hex(usize),
    Ascii85,
}

impl Lexer<'_> {
    fn word(&mut self, kind: TokenKind, at: Position) -> Result<&[u8], ProgramError> {
        match self.scan_next() {
            Ok(Some(t)) if t.kind == kind => Ok(&t.value),
            _ => Err(unsupported(at)),
        }
    }

    fn require(&mut self, kind: TokenKind, value: &[u8], at: Position) -> Result<(), ProgramError> {
        if self.word(kind, at)? != value {
            return Err(unsupported(at));
        }
        Ok(())
    }

    fn read_instruction(&mut self, at: Position) -> Result<Data, ProgramError> {
        let buffer = self
            .scan_token(StringSyntax::ReadBuffer)?
            .ok_or_else(|| unsupported(at))?;
        let size = match buffer.kind {
            TokenKind::String => buffer.value.len(),
            TokenKind::HexString => buffer.value.len().div_ceil(2),
            TokenKind::Number => {
                let size = std::str::from_utf8(&buffer.value)
                    .ok()
                    .and_then(|s| s.parse::<usize>().ok())
                    .ok_or_else(|| unsupported(at))?;
                self.require(TokenKind::Operator, b"string", at)?;
                size
            }
            _ => return Err(unsupported(at)),
        };
        let data = match self.word(TokenKind::Operator, at)? {
            b"readstring" => Data::Binary(size),
            b"readhexstring" => Data::Hex(size),
            _ => return Err(unsupported(at)),
        };
        self.require(TokenKind::Operator, b"pop", at)?;
        Ok(data)
    }

    // Validate disjoint program spans only. Reconstruct the byte position
    // from the original source on the error path, including prior payloads.
    fn validate_text(&self, start: usize) -> Result<(), LexError> {
        let text = self.source.get(start..self.offset).unwrap_or_default();
        if let Err(error) = std::str::from_utf8(text) {
            let mut cursor = Lexer::new(self.source);
            for _ in 0..start.saturating_add(error.valid_up_to()) {
                cursor.advance();
            }
            return Err(LexError::new(
                "invalid UTF-8 in PostScript program",
                cursor.position(),
            ));
        }
        Ok(())
    }

    fn consume_data(&mut self, data: Data, text_start: &mut usize) -> Result<(), LexError> {
        self.validate_text(*text_start)?;
        // Exactly one separator belongs to the instruction. The next byte
        // may itself be whitespace or a PostScript delimiter.
        if let Some(byte) = self.peek().filter(|b| whitespace(*b)) {
            self.advance();
            if byte == b'\r' && self.peek() == Some(b'\n') {
                self.advance();
            }
        }
        let start = self.position();
        match data {
            Data::Binary(size) => {
                if size > self.source.len().saturating_sub(self.offset) {
                    return Err(LexError::new("truncated inline readstring data", start));
                }
                for _ in 0..size {
                    self.advance();
                }
            }
            Data::Hex(size) => {
                for _ in 0..size {
                    for _ in 0..2 {
                        while self.peek().is_some_and(whitespace) {
                            self.advance();
                        }
                        if !self.peek().is_some_and(|b| b.is_ascii_hexdigit()) {
                            return Err(LexError::new(
                                "expected inline hex digit",
                                self.position(),
                            ));
                        }
                        self.advance();
                    }
                }
            }
            Data::Ascii85 => loop {
                let Some(byte) = self.peek() else {
                    return Err(LexError::new("unterminated inline ASCII85 data", start));
                };
                self.advance();
                if byte == b'~' && self.peek() == Some(b'>') {
                    self.advance();
                    break;
                }
            },
        }
        *text_start = self.offset;
        Ok(())
    }
}
