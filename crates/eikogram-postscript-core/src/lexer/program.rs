//! Inline file reads in executable PostScript. The standalone tokenizer has
//! no execution context and deliberately retains the Ruby token stream.

use std::collections::HashMap;

use super::{whitespace, LexError, Lexer, StringSyntax, Token, TokenKind};

/// Tokenize UTF-8 program text interleaved with inline currentfile data.
/// The file operators remain in the stream, but bytes read by them do not.
/// Tracks literal and named buffers for readstring and readline, including
/// buffers placed after the file by exch. Recognizes ASCII85 filter chains
/// supplied directly or in an image dictionary. Procedure bodies are scanned
/// without executing file operators.
/// Radix integers in the executable program are normalized to decimal.
///
/// # Errors
///
/// Returns a lexical error for invalid program text or incomplete inline data.
pub fn tokenize_program(source: &[u8]) -> Result<Vec<Token>, LexError> {
    let mut lexer = Lexer::new(source);
    let mut depth = 0usize;
    let mut marks = Vec::new();
    let mut operands = Operands::default();
    let mut buffers = HashMap::new();
    let mut text_start = 0;
    while let Some(token) = lexer.scan_next(StringSyntax::PostScript)? {
        match token.kind {
            TokenKind::Dsc => {}
            TokenKind::ProcOpen => depth = depth.saturating_add(1),
            TokenKind::ProcClose => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    operands.push(Operand::Other);
                }
            }
            _ if depth != 0 => {}
            TokenKind::DictOpen | TokenKind::ArrayOpen => {
                let nested = Operands {
                    dictionary: token.kind == TokenKind::DictOpen,
                    ..Operands::default()
                };
                marks.push(std::mem::replace(&mut operands, nested));
            }
            TokenKind::DictClose | TokenKind::ArrayClose => {
                let Some(parent) = marks.pop() else {
                    operands.values.clear();
                    continue;
                };
                let value = if operands.dictionary && token.kind == TokenKind::DictClose {
                    Operand::Dictionary {
                        ascii85: operands.has_ascii85_source(),
                    }
                } else {
                    Operand::Other
                };
                operands = parent;
                operands.push(value);
            }
            _ => {
                if let Some(read) = operands.observe(token, &mut buffers)? {
                    lexer.validate_text(text_start)?;
                    lexer.consume_data(read)?;
                    text_start = lexer.offset;
                }
            }
        }
    }
    lexer.validate_text(text_start)?;
    Ok(lexer.tokens)
}

enum Read {
    Binary(usize),
    Line(usize),
    Ascii85,
}

// Keep the number's position for diagnostics, but only require a valid
// byte count when a read actually uses the buffer.
type Length = Result<usize, (usize, usize)>;

// Keep only the operand information needed to find inline data. In particular,
// a filter produces the same file operand inside and outside a dictionary.
enum Operand {
    CurrentFile,
    Ascii85File,
    Name(Vec<u8>),
    Dictionary { ascii85: bool },
    Number(Length),
    Buffer(Length),
    False,
    Other,
}

#[derive(Default)]
struct Operands {
    dictionary: bool,
    values: Vec<Operand>,
}

impl Operands {
    fn push(&mut self, value: Operand) {
        // Keep operands before currentfile for exch and def. An unrelated
        // operator ends a candidate read, but a name followed by a non-buffer
        // value can still redefine a previously bound buffer.
        if !self.dictionary
            && matches!(value, Operand::Other)
            && !matches!(self.values.last(), Some(Operand::Name(_)))
        {
            self.values.clear();
            return;
        }
        self.values.push(value);
    }

    fn observe(
        &mut self,
        token: &mut Token,
        buffers: &mut HashMap<Vec<u8>, Length>,
    ) -> Result<Option<Read>, LexError> {
        use Operand::*;
        // Ruby's standalone tokenizer classifies radix integers as operators.
        // Give the document model the same numeric operand as decimal input.
        if token.kind == TokenKind::Operator {
            if let Some(number) = radix_integer(&token.value) {
                token.kind = TokenKind::Number;
                token.value = number.to_string().into_bytes();
            }
        }
        let mut read = None;
        let value = match (token.kind, token.value.as_slice()) {
            (TokenKind::Name, name) => Name(name.to_vec()),
            (TokenKind::Number, bytes) => Number(
                std::str::from_utf8(bytes)
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| token.position()),
            ),
            (TokenKind::String, bytes) => Buffer(Ok(bytes.len())),
            (TokenKind::HexString, digits) => Buffer(Ok(digits.len().div_ceil(2))),
            (TokenKind::Operator, b"def") => {
                self.define(buffers);
                return Ok(None);
            }
            (TokenKind::Operator, b"exch") => {
                if let [.., a, b] = self.values.as_mut_slice() {
                    std::mem::swap(a, b);
                } else {
                    self.values.clear();
                }
                return Ok(None);
            }
            (TokenKind::Operator, b"currentfile") => CurrentFile,
            (TokenKind::Operator, b"false") => False,
            (TokenKind::Operator, b"filter") => self.filter(),
            (TokenKind::Operator, b"string") => match self.values.last() {
                Some(&Number(count)) => {
                    self.values.pop();
                    Buffer(count)
                }
                _ => Other,
            },
            (TokenKind::Operator, consumer) => {
                if let Some(&count) = buffers.get(consumer) {
                    Buffer(count)
                } else {
                    read = self.inline_read(consumer)?;
                    Other
                }
            }
            _ => Other,
        };
        self.push(value);
        Ok(read)
    }

    fn define(&mut self, buffers: &mut HashMap<Vec<u8>, Length>) {
        let value = self.values.pop();
        let Some(Operand::Name(name)) = self.values.pop() else {
            return;
        };
        if let Some(Operand::Buffer(length)) = value {
            buffers.insert(name, length);
        } else {
            buffers.remove(&name);
        }
    }

    fn filter(&mut self) -> Operand {
        use Operand::*;
        let Some(Name(name)) = self.values.pop() else {
            return Other;
        };
        // A parameter dictionary belongs to the filter, between file and name.
        if matches!(self.values.last(), Some(Dictionary { .. })) {
            self.values.pop();
        }
        match self.values.pop() {
            Some(CurrentFile) if name == b"ASCII85Decode" => Ascii85File,
            Some(Ascii85File) => Ascii85File,
            _ => Other,
        }
    }

    fn has_ascii85_source(&self) -> bool {
        // The last DataSource key wins. A name in a value slot is just data.
        self.values
            .chunks_exact(2)
            .rev()
            .find_map(|pair| match pair {
                [Operand::Name(name), value] if name == b"DataSource" => {
                    Some(matches!(value, Operand::Ascii85File))
                }
                _ => None,
            })
            .unwrap_or(false)
    }

    fn inline_read(&self, consumer: &[u8]) -> Result<Option<Read>, LexError> {
        use Operand::*;
        let read = match (consumer, self.values.as_slice()) {
            (
                b"readstring" | b"readline",
                [.., source @ (CurrentFile | Ascii85File), Buffer(count)],
            ) => {
                let count = count.map_err(|position| {
                    let operator = String::from_utf8_lossy(consumer);
                    LexError::new(format!("invalid inline {operator} length"), position)
                })?;
                match (source, count) {
                    (CurrentFile, _) if consumer == b"readline" => Some(Read::Line(count)),
                    (_, 0) => None,
                    (Ascii85File, _) => Some(Read::Ascii85),
                    _ => Some(Read::Binary(count)),
                }
            }
            (b"flushfile" | b"image" | b"imagemask", [.., Ascii85File])
            | (b"image" | b"imagemask", [.., Dictionary { ascii85: true }])
            | (b"colorimage", [.., Ascii85File, False, Number(Ok(1 | 3 | 4))]) => {
                Some(Read::Ascii85)
            }
            _ => None,
        };
        Ok(read)
    }
}

fn radix_integer(bytes: &[u8]) -> Option<i32> {
    if !bytes.first()?.is_ascii_digit() {
        return None;
    }
    let (base, digits) = std::str::from_utf8(bytes).ok()?.split_once('#')?;
    let radix = base.parse().ok()?;
    if !(2..=36).contains(&radix) || !digits.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    u32::from_str_radix(digits, radix)
        .ok()
        .map(|bits| bits as i32)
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
        if self.peek().is_some_and(whitespace) {
            self.consume_separator();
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
            Read::Line(capacity) => self.consume_line(capacity),
            Read::Ascii85 => self.consume_ascii85(),
        }
    }

    fn consume_separator(&mut self) {
        let cr = self.peek() == Some(b'\r');
        self.advance();
        if cr && self.peek() == Some(b'\n') {
            self.advance();
        }
    }

    fn consume_line(&mut self, capacity: usize) -> Result<(), LexError> {
        let start = self.offset;
        while let Some(byte) = self.peek() {
            if matches!(byte, b'\r' | b'\n') {
                self.consume_separator();
                break;
            }
            if self.offset.saturating_sub(start) == capacity {
                return Err(self.error("inline readline exceeds buffer length", self.position()));
            }
            self.advance();
        }
        Ok(())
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
