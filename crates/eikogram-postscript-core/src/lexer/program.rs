//! File reads are meaningful only in executable code. Keep the standalone
//! Ruby-compatible tokenizer independent of these program-level rules.

use super::{whitespace, LexError, Lexer, StringSyntax, Token, TokenKind};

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
    let mut sources = ImageSources::default();
    let mut marks: Vec<Frame> = Vec::new();
    while let Some(token) = lexer.scan_next()? {
        let position = token.position();
        sources.observe(token)?;
        match (token.kind, token.value.as_slice(), marks.last_mut()) {
            (TokenKind::ProcOpen, _, parent) => {
                let file = lexer.scan_procedure()?;
                sources.push(file);
                if let Some(parent) = parent {
                    parent.composite(file);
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
                let data = lexer.read_instruction(position)?;
                lexer.consume_data(data, &mut text_start)?;
                if let Some(parent) = parent {
                    parent.slot = Slot::Invalid;
                }
            }
            (TokenKind::DictOpen | TokenKind::ArrayOpen, _, _) => {
                marks.push(Frame {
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
                }
                sources.push(closed.procedure);
                if let Some(parent) = marks.last_mut() {
                    parent.composite(closed.procedure);
                }
            }
            (_, _, Some(dict)) => dict.observe(token)?,
            _ => {}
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
    slot: Slot,
    inline: Option<Position>,
    procedure: Option<Position>,
}

#[derive(PartialEq)]
enum Slot {
    Key,
    Value,
    Source,
    AfterAscii85,
    Array,
    Invalid,
}

impl Frame {
    fn composite(&mut self, file: Option<Position>) {
        if matches!(self.slot, Slot::Source | Slot::Array) {
            self.procedure = self.procedure.or(file);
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
        if self.slot == Slot::Array {
            return Ok(());
        }
        match (token.kind, token.value.as_slice()) {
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

// Only an image consumer makes a procedure a source. For planar colorimage
// we need only the most recent file procedure and how many sources follow it.
#[derive(Clone, Copy, Default)]
enum ImageSources {
    #[default]
    Idle,
    File {
        at: Position,
        following: usize,
    },
    AwaitCount {
        at: Position,
        following: usize,
    },
    AwaitColorImage(Position),
}

impl ImageSources {
    fn push(&mut self, file: Option<Position>) {
        *self = match (file, *self) {
            (Some(at), _) => Self::File { at, following: 0 },
            (None, Self::File { at, following }) => Self::File {
                at,
                following: following.saturating_add(1),
            },
            _ => Self::Idle,
        };
    }

    fn observe(&mut self, token: &Token) -> Result<(), ProgramError> {
        use ImageSources::*;
        *self = match (*self, token.kind, token.value.as_slice()) {
            (
                File { at, following: 0 },
                TokenKind::Operator,
                b"image" | b"imagemask" | b"colorimage",
            )
            | (AwaitColorImage(at), TokenKind::Operator, b"colorimage") => {
                return Err(unsupported(at))
            }
            (File { at, following }, TokenKind::Operator, flag @ (b"true" | b"false"))
                if flag == b"true" || following == 0 =>
            {
                AwaitCount { at, following }
            }
            (AwaitCount { at, following }, TokenKind::Number, count) => {
                let components = std::str::from_utf8(count)
                    .ok()
                    .and_then(|s| s.parse::<usize>().ok());
                if components.is_some_and(|n| n > following) {
                    AwaitColorImage(at)
                } else {
                    Idle
                }
            }
            // Binding or restricting access leaves the procedure on the stack.
            (file @ File { .. }, TokenKind::Operator, b"bind" | b"readonly" | b"executeonly")
            | (file @ File { .. }, TokenKind::ProcOpen, _) => file,
            (File { .. }, TokenKind::String | TokenKind::HexString, _) => {
                self.push(None);
                return Ok(());
            }
            _ => Idle,
        };
        Ok(())
    }
}

enum Data {
    Binary(usize),
    Hex(usize),
    Ascii85,
}

impl Lexer<'_> {
    // Retain all tokens for the model's brace validation, without executing
    // any reads. Only an executable currentfile can supply image bytes.
    fn scan_procedure(&mut self) -> Result<Option<Position>, LexError> {
        let mut depth = 1usize;
        let mut file = None;
        while let Some(token) = self.scan_next()? {
            match (token.kind, token.value.as_slice()) {
                (TokenKind::ProcOpen, _) => depth = depth.saturating_add(1),
                (TokenKind::ProcClose, _) => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                (TokenKind::Operator, b"currentfile") => {
                    file.get_or_insert(token.position());
                }
                _ => {}
            }
        }
        Ok(file)
    }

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
