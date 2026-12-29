//! The PostScript page model: a typed operator stream parsed from the token
//! stream, plus its PostScript source serializer.
//!
//! The model is the Rust counterpart of the Ruby gem's `Model::Program` for
//! the drawing subset the Eikogram Drawing Model projection speaks. A
//! [`Document`] is the DSC [`Header`] plus its [`Page`]s; a page is an ordered
//! list of typed [`Op`]s. PS is a stack language, so the parser runs the
//! operand stack while walking the tokens and folds the operand literals into
//! the operators that consume them.
//!
//! Operators the model does not name stay in the stream as
//! [`Op::Unsupported`] (and operators whose operands do not fit as
//! [`Op::Malformed`]), so the eikogram projection can report them loudly
//! instead of dropping them.
//!
//! # Boundaries
//!
//! This module knows PostScript operators only; it carries no eikogram
//! concepts. The projection lives in [`crate::eikogram`].

use eikogram_postscript_core::dsc::Header;
use eikogram_postscript_core::lexer::{tokenize_program, ProgramError};
use eikogram_postscript_core::serialize::emit_string;
use eikogram_postscript_core::{LexError, Token, TokenKind};

/// An error parsing PostScript program text or inline data.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    /// The lexer rejected the source.
    #[error(transparent)]
    Lex(#[from] LexError),
    /// The extent of an inline payload cannot be determined safely.
    #[error("unsupported inline data at line {line}, column {column}")]
    UnsupportedInlineData { line: usize, column: usize },
    /// A number token did not parse as a floating point number.
    #[error("malformed number {value:?} at line {line}, column {column}")]
    Number {
        value: String,
        line: usize,
        column: usize,
    },
    /// A closing brace has no matching procedure opener.
    #[error("unexpected closing delimiter {value:?} at line {line}, column {column}")]
    UnexpectedClose {
        value: String,
        line: usize,
        column: usize,
    },
    /// The source ended before the innermost procedure was closed.
    #[error("unterminated composite starting with {value:?} at line {line}, column {column}")]
    Unterminated {
        value: String,
        line: usize,
        column: usize,
    },
}

/// A parsed PostScript document: the DSC header and its ordered pages.
#[derive(Debug, PartialEq)]
pub struct Document {
    pub header: Header,
    pub pages: Vec<Page>,
}

/// One PostScript page: the operator stream between page boundaries
/// (`showpage` ends a page; the delimiter itself is not an op).
#[derive(Debug, Default, PartialEq)]
pub struct Page {
    pub ops: Vec<Op>,
}

/// One typed PostScript operator with its operands attached.
///
/// Coordinates are in PostScript user space (the parser does not interpret
/// them); the projection resolves them against the CTM and the page
/// bounding box.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    // Path construction.
    Newpath,
    Moveto {
        x: f64,
        y: f64,
    },
    Rmoveto {
        dx: f64,
        dy: f64,
    },
    Lineto {
        x: f64,
        y: f64,
    },
    Rlineto {
        dx: f64,
        dy: f64,
    },
    Curveto {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        x3: f64,
        y3: f64,
    },
    Rcurveto {
        dx1: f64,
        dy1: f64,
        dx2: f64,
        dy2: f64,
        dx3: f64,
        dy3: f64,
    },
    Arc {
        x: f64,
        y: f64,
        radius: f64,
        angle1: f64,
        angle2: f64,
    },
    Arcn {
        x: f64,
        y: f64,
        radius: f64,
        angle1: f64,
        angle2: f64,
    },
    Closepath,

    // Painting.
    Fill,
    Stroke,
    Eofill,
    Clip,
    Eoclip,

    // Colour.
    Setgray {
        gray: f64,
    },
    Setrgbcolor {
        red: f64,
        green: f64,
        blue: f64,
    },
    Setcmykcolor {
        cyan: f64,
        magenta: f64,
        yellow: f64,
        key: f64,
    },
    Sethsbcolor {
        hue: f64,
        saturation: f64,
        brightness: f64,
    },

    // Graphics state.
    Gsave,
    Grestore,
    Setlinewidth {
        width: f64,
    },
    Setlinecap {
        code: i64,
    },
    Setlinejoin {
        code: i64,
    },
    Setmiterlimit {
        limit: f64,
    },
    Setdash {
        pattern: Vec<f64>,
        offset: f64,
    },

    // Transformations.
    Translate {
        tx: f64,
        ty: f64,
    },
    Scale {
        sx: f64,
        sy: f64,
    },
    Rotate {
        angle: f64,
    },
    Concat {
        matrix: [f64; 6],
    },

    // Text.
    Findfont {
        name: String,
    },
    Scalefont {
        size: f64,
    },
    Setfont,
    Show {
        text: Vec<u8>,
    },

    /// An operator the model does not represent; the projection records it
    /// as a loss.
    Unsupported {
        keyword: String,
    },
    /// A known operator whose operands did not fit; the projection records
    /// it as a loss.
    Malformed {
        keyword: String,
    },
}

/// An operand on the simulated PostScript operand stack.
#[derive(Debug, Clone, PartialEq)]
enum Operand {
    Number(f64),
    Name(String),
    /// Bytes of a string or hex-string literal.
    Text(Vec<u8>),
    /// Only numeric arrays are used by setdash and concat.
    Array(Vec<f64>),
    /// The result of `findfont`.
    Font(String),
    /// The result of `scalefont`.
    ScaledFont {
        name: String,
        size: f64,
    },
    /// A procedure, dictionary, or other composite the model does not parse.
    Other,
}

impl Document {
    /// Parses PostScript source into the page model.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::parse_bytes`].
    pub fn parse(source: &str) -> Result<Self, ParseError> {
        Self::parse_bytes(source.as_bytes())
    }

    /// Parses UTF-8 program text interleaved with inline data. Pass the
    /// original bytes so file offsets and binary payloads are preserved.
    /// Only the following executable `currentfile` expressions consume data.
    ///
    /// * `currentfile buffer readstring pop` skips the buffer length in bytes.
    ///   `readhexstring` skips two hex digits per byte, ignoring whitespace.
    ///   The buffer is a string literal, a hex string literal or `n string`
    ///   with a nonnegative decimal integer length.
    /// * `<< /DataSource currentfile /ASCII85Decode filter >> image` or
    ///   `imagemask` skips through the first `~>`. One `/FlateDecode filter`
    ///   may follow the ASCII85 filter. Image data is not decoded.
    ///
    /// The file operators remain [`Op::Unsupported`]. Procedure bodies are
    /// scanned without performing reads. Defining or loading a procedure
    /// does not consume data. Indirect reads through named calls, image
    /// sources and control operators (`exec`, `if`, `ifelse`, `repeat`, `loop`,
    /// `for`, `forall`, `stopped`) are rejected at the original `currentfile`,
    /// including procedures obtained with `//name`, `load` or dictionary `get`.
    ///
    /// # Errors
    ///
    /// Other executable uses of `currentfile` return
    /// [`ParseError::UnsupportedInlineData`], including named buffers bound
    /// via `def`, `exch`, `readline`, `colorimage`, radix-number lengths and
    /// all other filter chains. Invalid program text, malformed numbers,
    /// truncated data and unbalanced procedure braces are also errors.
    pub fn parse_bytes(source: &[u8]) -> Result<Self, ParseError> {
        let tokens = tokenize_program(source).map_err(|err| match err {
            ProgramError::Lex(err) => ParseError::Lex(err),
            ProgramError::UnsupportedInlineData(line, column) => {
                ParseError::UnsupportedInlineData { line, column }
            }
        })?;
        let (header, _counts) = Header::from_tokens(&tokens);
        let pages = Parser::new(&tokens).run()?;
        Ok(Document { header, pages })
    }

    /// Serializes the model to PostScript source bytes.
    ///
    /// The header emits the DSC comments carried by the [`Header`], and each
    /// page emits its ops followed by `showpage`. Operators are written with
    /// operands on their own lines, the shape the Ruby serializer writes.
    #[must_use]
    pub fn to_source(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.emit_header(&mut out);
        for page in &self.pages {
            for op in &page.ops {
                emit_op(&mut out, op);
            }
            emit_line(&mut out, "showpage");
        }
        out
    }

    /// Serializes the model to PostScript source text, failing when a
    /// hand-built string op carries non-UTF-8 bytes.
    ///
    /// # Errors
    ///
    /// Returns [`std::string::FromUtf8Error`] when the output is not valid
    /// UTF-8.
    pub fn to_source_string(&self) -> Result<String, std::string::FromUtf8Error> {
        String::from_utf8(self.to_source())
    }

    fn emit_header(&self, out: &mut Vec<u8>) {
        let mut first = String::from("%!PS-Adobe-3.0");
        if self.header.epsf {
            first.push_str(" EPSF-3.0");
        }
        emit_line(out, &first);
        if let Some(creator) = &self.header.creator {
            out.extend_from_slice(b"%%Creator: ");
            out.extend_from_slice(creator);
            out.push(b'\n');
        }
        if let Some([llx, lly, urx, ury]) = self.header.bounding_box {
            emit_line(
                out,
                &format!(
                    "%%BoundingBox: {} {} {} {}",
                    number_text(llx),
                    number_text(lly),
                    number_text(urx),
                    number_text(ury)
                ),
            );
        }
        if let Some([llx, lly, urx, ury]) = self.header.hires_bounding_box {
            emit_line(
                out,
                &format!(
                    "%%HiResBoundingBox: {} {} {} {}",
                    number_text(llx),
                    number_text(lly),
                    number_text(urx),
                    number_text(ury)
                ),
            );
        }
        if let Some(title) = &self.header.title {
            out.extend_from_slice(b"%%Title: ");
            out.extend_from_slice(title);
            out.push(b'\n');
        }
        if let Some(date) = &self.header.creation_date {
            out.extend_from_slice(b"%%CreationDate: ");
            out.extend_from_slice(date);
            out.push(b'\n');
        }
        if let (Some(count), Some(pages)) = (&self.header.page_count, &self.header.pages) {
            emit_line(out, &format!("%%Pages: {count} {pages}"));
        }
        if let Some(level) = &self.header.language_level {
            emit_line(out, &format!("%%LanguageLevel: {level}"));
        }
        for custom in &self.header.custom {
            out.extend_from_slice(b"%%");
            out.extend_from_slice(custom);
            out.push(b'\n');
        }
        emit_line(out, "%%EndComments");
    }
}

impl Page {
    /// A page with the given ops.
    #[must_use]
    pub fn new(ops: Vec<Op>) -> Self {
        Page { ops }
    }
}

/// The module-level DSC header for a document with the given dimensions.
#[must_use]
pub fn page_header(width: f64, height: f64) -> Header {
    let mut header = Header::default();
    header.bounding_box = Some([0.0, 0.0, width, height]);
    header.creator =
        Some(format!("eikogram-postscript {}", env!("CARGO_PKG_VERSION")).into_bytes());
    header.language_level = Some("3".to_string());
    header
}

// ---------------------------------------------------------------------------
// Parser: token stream -> typed operator stream.
// ---------------------------------------------------------------------------

struct Parser<'a> {
    tokens: &'a [Token],
    /// Each mark saves the operands below it, leaving a fresh stack above it.
    marks: Vec<Vec<Operand>>,
    stack: Vec<Operand>,
    ops: Vec<Op>,
    pages: Vec<Page>,
}

impl<'a> Parser<'a> {
    fn new(tokens: &'a [Token]) -> Self {
        Parser {
            tokens,
            marks: Vec::new(),
            stack: Vec::new(),
            ops: Vec::new(),
            pages: Vec::new(),
        }
    }

    fn run(mut self) -> Result<Vec<Page>, ParseError> {
        let mut procedures = Vec::new();
        for token in self.tokens {
            match token.kind {
                TokenKind::ProcOpen => procedures.push(token),
                TokenKind::ProcClose => {
                    if procedures.pop().is_none() {
                        return Err(ParseError::UnexpectedClose {
                            value: "}".to_string(),
                            line: token.line,
                            column: token.column,
                        });
                    }
                    if procedures.is_empty() {
                        self.stack.push(Operand::Other);
                    }
                }
                // Procedure bodies are data. Only braces affect their extent.
                _ if !procedures.is_empty() => {}
                TokenKind::Number => self.stack.push(Operand::Number(parse_number(token)?)),
                TokenKind::Name => self.stack.push(Operand::Name(
                    String::from_utf8_lossy(&token.value).into_owned(),
                )),
                TokenKind::String => self.stack.push(Operand::Text(token.value.clone())),
                TokenKind::HexString => self.stack.push(Operand::Text(decode_hex(&token.value))),
                TokenKind::ArrayOpen
                | TokenKind::ArrayClose
                | TokenKind::DictOpen
                | TokenKind::DictClose
                | TokenKind::Operator => self.operator(&String::from_utf8_lossy(&token.value)),
                _ => {}
            }
        }
        if let Some(open) = procedures.last() {
            return Err(ParseError::Unterminated {
                value: "{".to_string(),
                line: open.line,
                column: open.column,
            });
        }
        if !self.ops.is_empty() {
            self.finish_page();
        }
        Ok(self.pages)
    }

    fn finish_page(&mut self) {
        let ops = std::mem::take(&mut self.ops);
        self.pages.push(Page { ops });
    }

    fn pop_mark(&mut self) -> Option<Vec<Operand>> {
        let below = self.marks.pop()?;
        Some(std::mem::replace(&mut self.stack, below))
    }

    fn close_mark(&mut self, keyword: &str) {
        let Some(elements) = self.pop_mark() else {
            self.malformed(keyword);
            return;
        };
        let operand = if keyword == "]" {
            elements
                .into_iter()
                .map(|element| match element {
                    Operand::Number(value) => Some(value),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
                .map_or(Operand::Other, Operand::Array)
        } else {
            Operand::Other
        };
        self.stack.push(operand);
    }

    fn malformed(&mut self, keyword: &str) {
        self.ops.push(Op::Malformed {
            keyword: keyword.to_string(),
        });
    }

    /// Pops the top `N` operands when they are all numbers (in push order).
    fn pop_numbers<const N: usize>(&mut self) -> Option<[f64; N]> {
        if self.stack.len() < N {
            return None;
        }
        let start = self.stack.len() - N;
        let mut values = [0.0; N];
        for (offset, slot) in values.iter_mut().enumerate() {
            match self.stack.get(start + offset) {
                Some(Operand::Number(value)) => *slot = *value,
                _ => return None,
            }
        }
        self.stack.truncate(start);
        Some(values)
    }

    fn unary(&mut self, keyword: &str, build: impl FnOnce(f64) -> Op) {
        if let Some([value]) = self.pop_numbers::<1>() {
            self.ops.push(build(value));
        } else {
            self.malformed(keyword);
        }
    }

    fn binary(&mut self, keyword: &str, build: impl FnOnce(f64, f64) -> Op) {
        if let Some([first, second]) = self.pop_numbers::<2>() {
            self.ops.push(build(first, second));
        } else {
            self.malformed(keyword);
        }
    }

    fn pop_font(&mut self) -> Option<String> {
        match self.stack.pop()? {
            Operand::Font(name) => Some(name),
            Operand::ScaledFont { name, .. } => Some(name),
            other => {
                self.stack.push(other);
                None
            }
        }
    }

    fn pop_font_name(&mut self) -> Option<String> {
        match self.stack.pop()? {
            Operand::Name(name) => Some(name),
            Operand::Text(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
            other => {
                self.stack.push(other);
                None
            }
        }
    }

    fn pop_text(&mut self) -> Option<Vec<u8>> {
        match self.stack.pop()? {
            Operand::Text(bytes) => Some(bytes),
            Operand::Name(name) => Some(name.into_bytes()),
            other => {
                self.stack.push(other);
                None
            }
        }
    }

    fn pop_numeric_array(&mut self) -> Option<Vec<f64>> {
        match self.stack.pop()? {
            Operand::Array(values) => Some(values),
            _ => None,
        }
    }

    fn operator(&mut self, keyword: &str) {
        match keyword {
            // These operators share a mark. They need not occur in pairs or
            // even in the same procedure.
            "[" | "<<" | "mark" => self.marks.push(std::mem::take(&mut self.stack)),
            "]" | ">>" => self.close_mark(keyword),
            "cleartomark" | "pdfmark" => {
                if self.pop_mark().is_none() {
                    self.malformed(keyword);
                } else if keyword == "pdfmark" {
                    self.ops.push(Op::Unsupported {
                        keyword: keyword.to_string(),
                    });
                }
            }
            "true" | "false" | "null" if !self.marks.is_empty() => self.stack.push(Operand::Other),

            // Path construction.
            "newpath" => self.ops.push(Op::Newpath),
            "closepath" => self.ops.push(Op::Closepath),
            "moveto" => self.binary("moveto", |x, y| Op::Moveto { x, y }),
            "rmoveto" => self.binary("rmoveto", |dx, dy| Op::Rmoveto { dx, dy }),
            "lineto" => self.binary("lineto", |x, y| Op::Lineto { x, y }),
            "rlineto" => self.binary("rlineto", |dx, dy| Op::Rlineto { dx, dy }),
            "curveto" => {
                if let Some([x1, y1, x2, y2, x3, y3]) = self.pop_numbers::<6>() {
                    self.ops.push(Op::Curveto {
                        x1,
                        y1,
                        x2,
                        y2,
                        x3,
                        y3,
                    });
                } else {
                    self.malformed(keyword);
                }
            }
            "rcurveto" => {
                if let Some([dx1, dy1, dx2, dy2, dx3, dy3]) = self.pop_numbers::<6>() {
                    self.ops.push(Op::Rcurveto {
                        dx1,
                        dy1,
                        dx2,
                        dy2,
                        dx3,
                        dy3,
                    });
                } else {
                    self.malformed(keyword);
                }
            }
            "arc" | "arcn" => {
                if let Some([x, y, radius, angle1, angle2]) = self.pop_numbers::<5>() {
                    if keyword == "arcn" {
                        self.ops.push(Op::Arcn {
                            x,
                            y,
                            radius,
                            angle1,
                            angle2,
                        });
                    } else {
                        self.ops.push(Op::Arc {
                            x,
                            y,
                            radius,
                            angle1,
                            angle2,
                        });
                    }
                } else {
                    self.malformed(keyword);
                }
            }

            // Painting.
            "fill" => self.ops.push(Op::Fill),
            "stroke" => self.ops.push(Op::Stroke),
            "eofill" => self.ops.push(Op::Eofill),
            "clip" => self.ops.push(Op::Clip),
            "eoclip" => self.ops.push(Op::Eoclip),

            // Colour.
            "setgray" => self.unary("setgray", |gray| Op::Setgray { gray }),
            "setrgbcolor" => {
                if let Some([red, green, blue]) = self.pop_numbers::<3>() {
                    self.ops.push(Op::Setrgbcolor { red, green, blue });
                } else {
                    self.malformed(keyword);
                }
            }
            "setcmykcolor" => {
                if let Some([cyan, magenta, yellow, key]) = self.pop_numbers::<4>() {
                    self.ops.push(Op::Setcmykcolor {
                        cyan,
                        magenta,
                        yellow,
                        key,
                    });
                } else {
                    self.malformed(keyword);
                }
            }
            "sethsbcolor" => {
                if let Some([hue, saturation, brightness]) = self.pop_numbers::<3>() {
                    self.ops.push(Op::Sethsbcolor {
                        hue,
                        saturation,
                        brightness,
                    });
                } else {
                    self.malformed(keyword);
                }
            }

            // Graphics state.
            "gsave" => self.ops.push(Op::Gsave),
            "grestore" => self.ops.push(Op::Grestore),
            "setlinewidth" => self.unary("setlinewidth", |width| Op::Setlinewidth { width }),
            "setlinecap" => self.unary("setlinecap", |code| Op::Setlinecap {
                code: code.round() as i64,
            }),
            "setlinejoin" => self.unary("setlinejoin", |code| Op::Setlinejoin {
                code: code.round() as i64,
            }),
            "setmiterlimit" => self.unary("setmiterlimit", |limit| Op::Setmiterlimit { limit }),
            "setdash" => {
                let Some([offset]) = self.pop_numbers::<1>() else {
                    self.malformed(keyword);
                    return;
                };
                match self.pop_numeric_array() {
                    Some(pattern) => self.ops.push(Op::Setdash { pattern, offset }),
                    None => self.malformed(keyword),
                }
            }

            // Transformations.
            "translate" => self.binary("translate", |tx, ty| Op::Translate { tx, ty }),
            "scale" => self.binary("scale", |sx, sy| Op::Scale { sx, sy }),
            "rotate" => self.unary("rotate", |angle| Op::Rotate { angle }),
            "concat" => match self
                .pop_numeric_array()
                .and_then(|values| values.try_into().ok())
            {
                Some(matrix) => self.ops.push(Op::Concat { matrix }),
                None => self.malformed(keyword),
            },

            // Text.
            "findfont" => match self.pop_font_name() {
                Some(name) => {
                    self.stack.push(Operand::Font(name.clone()));
                    self.ops.push(Op::Findfont { name });
                }
                None => self.malformed(keyword),
            },
            "scalefont" => match self.pop_numbers::<1>() {
                Some([size]) => {
                    if let Some(name) = self.pop_font() {
                        self.stack.push(Operand::ScaledFont { name, size });
                    }
                    self.ops.push(Op::Scalefont { size });
                }
                None => self.malformed(keyword),
            },
            "setfont" => match self.pop_font() {
                Some(_) => self.ops.push(Op::Setfont),
                None => self.malformed(keyword),
            },
            "show" => match self.pop_text() {
                Some(text) => self.ops.push(Op::Show { text }),
                None => self.malformed(keyword),
            },

            // Device.
            "showpage" => self.finish_page(),

            _ => self.ops.push(Op::Unsupported {
                keyword: keyword.to_string(),
            }),
        }
    }
}

fn parse_number(token: &Token) -> Result<f64, ParseError> {
    let text = std::str::from_utf8(&token.value).unwrap_or_default();
    text.parse::<f64>().map_err(|_| ParseError::Number {
        value: String::from_utf8_lossy(&token.value).into_owned(),
        line: token.line,
        column: token.column,
    })
}

/// Decodes the hex digits of a hex-string token (odd counts pad the low
/// nibble with zero, as PostScript does).
fn decode_hex(digits: &[u8]) -> Vec<u8> {
    fn nibble(byte: u8) -> u8 {
        match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            b'A'..=b'F' => byte - b'A' + 10,
            _ => 0,
        }
    }
    let mut out = Vec::with_capacity(digits.len().div_ceil(2));
    for chunk in digits.chunks(2) {
        let high = chunk.first().map(|byte| nibble(*byte)).unwrap_or(0);
        let low = chunk.get(1).map(|byte| nibble(*byte)).unwrap_or(0);
        out.push((high << 4) | low);
    }
    out
}

// ---------------------------------------------------------------------------
// Serializer: typed operator stream -> PostScript source.
// ---------------------------------------------------------------------------

/// A floating point number as a PostScript literal that round-trips through
/// the tokenizer.
fn number_text(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    if !value.is_finite() {
        return "0".to_string();
    }
    format!("{value}")
}

fn emit_line(out: &mut Vec<u8>, line: &str) {
    out.extend_from_slice(line.as_bytes());
    out.push(b'\n');
}

fn emit_number(out: &mut Vec<u8>, value: f64) {
    emit_line(out, &number_text(value));
}

fn emit_array(out: &mut Vec<u8>, values: &[f64]) {
    out.extend_from_slice(b"[ ");
    for value in values {
        out.extend_from_slice(number_text(*value).as_bytes());
        out.push(b' ');
    }
    out.extend_from_slice(b"]\n");
}

fn simple_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !b"()<>[]{}/%".contains(&byte))
}

fn emit_font_name(out: &mut Vec<u8>, name: &str) {
    if simple_name(name) {
        out.push(b'/');
        out.extend_from_slice(name.as_bytes());
        out.push(b'\n');
    } else {
        out.extend_from_slice(&emit_string(name.as_bytes()));
        out.push(b'\n');
    }
}

fn emit_op(out: &mut Vec<u8>, op: &Op) {
    match op {
        Op::Newpath => emit_line(out, "newpath"),
        Op::Moveto { x, y } => {
            emit_number(out, *x);
            emit_number(out, *y);
            emit_line(out, "moveto");
        }
        Op::Rmoveto { dx, dy } => {
            emit_number(out, *dx);
            emit_number(out, *dy);
            emit_line(out, "rmoveto");
        }
        Op::Lineto { x, y } => {
            emit_number(out, *x);
            emit_number(out, *y);
            emit_line(out, "lineto");
        }
        Op::Rlineto { dx, dy } => {
            emit_number(out, *dx);
            emit_number(out, *dy);
            emit_line(out, "rlineto");
        }
        Op::Curveto {
            x1,
            y1,
            x2,
            y2,
            x3,
            y3,
        } => {
            for value in [x1, y1, x2, y2, x3, y3] {
                emit_number(out, *value);
            }
            emit_line(out, "curveto");
        }
        Op::Rcurveto {
            dx1,
            dy1,
            dx2,
            dy2,
            dx3,
            dy3,
        } => {
            for value in [dx1, dy1, dx2, dy2, dx3, dy3] {
                emit_number(out, *value);
            }
            emit_line(out, "rcurveto");
        }
        Op::Arc {
            x,
            y,
            radius,
            angle1,
            angle2,
        } => {
            for value in [x, y, radius, angle1, angle2] {
                emit_number(out, *value);
            }
            emit_line(out, "arc");
        }
        Op::Arcn {
            x,
            y,
            radius,
            angle1,
            angle2,
        } => {
            for value in [x, y, radius, angle1, angle2] {
                emit_number(out, *value);
            }
            emit_line(out, "arcn");
        }
        Op::Closepath => emit_line(out, "closepath"),
        Op::Fill => emit_line(out, "fill"),
        Op::Stroke => emit_line(out, "stroke"),
        Op::Eofill => emit_line(out, "eofill"),
        Op::Clip => emit_line(out, "clip"),
        Op::Eoclip => emit_line(out, "eoclip"),
        Op::Setgray { gray } => {
            emit_number(out, *gray);
            emit_line(out, "setgray");
        }
        Op::Setrgbcolor { red, green, blue } => {
            for value in [red, green, blue] {
                emit_number(out, *value);
            }
            emit_line(out, "setrgbcolor");
        }
        Op::Setcmykcolor {
            cyan,
            magenta,
            yellow,
            key,
        } => {
            for value in [cyan, magenta, yellow, key] {
                emit_number(out, *value);
            }
            emit_line(out, "setcmykcolor");
        }
        Op::Sethsbcolor {
            hue,
            saturation,
            brightness,
        } => {
            for value in [hue, saturation, brightness] {
                emit_number(out, *value);
            }
            emit_line(out, "sethsbcolor");
        }
        Op::Gsave => emit_line(out, "gsave"),
        Op::Grestore => emit_line(out, "grestore"),
        Op::Setlinewidth { width } => {
            emit_number(out, *width);
            emit_line(out, "setlinewidth");
        }
        Op::Setlinecap { code } => {
            emit_line(out, &code.to_string());
            emit_line(out, "setlinecap");
        }
        Op::Setlinejoin { code } => {
            emit_line(out, &code.to_string());
            emit_line(out, "setlinejoin");
        }
        Op::Setmiterlimit { limit } => {
            emit_number(out, *limit);
            emit_line(out, "setmiterlimit");
        }
        Op::Setdash { pattern, offset } => {
            emit_array(out, pattern);
            emit_number(out, *offset);
            emit_line(out, "setdash");
        }
        Op::Translate { tx, ty } => {
            emit_number(out, *tx);
            emit_number(out, *ty);
            emit_line(out, "translate");
        }
        Op::Scale { sx, sy } => {
            emit_number(out, *sx);
            emit_number(out, *sy);
            emit_line(out, "scale");
        }
        Op::Rotate { angle } => {
            emit_number(out, *angle);
            emit_line(out, "rotate");
        }
        Op::Concat { matrix } => {
            emit_array(out, matrix);
            emit_line(out, "concat");
        }
        Op::Findfont { name } => {
            emit_font_name(out, name);
            emit_line(out, "findfont");
        }
        Op::Scalefont { size } => {
            emit_number(out, *size);
            emit_line(out, "scalefont");
        }
        Op::Setfont => emit_line(out, "setfont"),
        Op::Show { text } => {
            out.extend_from_slice(&emit_string(text));
            out.push(b'\n');
            emit_line(out, "show");
        }
        Op::Unsupported { keyword } => {
            emit_line(out, &format!("% unsupported operator: {keyword}"));
        }
        Op::Malformed { keyword } => {
            emit_line(out, &format!("% malformed operator: {keyword}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unexpected_braces_point_to_the_offending_token_even_after_marks() {
        for prefix in ["", "{ [ }", "[ <<", "<< { >> }"] {
            let source = format!("{prefix}\n  }}");
            assert_eq!(
                Document::parse(&source),
                Err(ParseError::UnexpectedClose {
                    value: "}".to_string(),
                    line: 2,
                    column: 3,
                }),
                "{source:?}"
            );
        }
    }

    #[test]
    fn unterminated_procedures_point_to_the_innermost_unclosed_brace() {
        for prefix in ["{", "[", "<<"] {
            let source = format!("{prefix}\n  {{ {{ showpage }}");
            assert_eq!(
                Document::parse(&source),
                Err(ParseError::Unterminated {
                    value: "{".to_string(),
                    line: 2,
                    column: 3,
                }),
                "{source:?}"
            );
        }
    }

    #[test]
    fn mark_consumers_restore_the_operands_below_the_mark() {
        let document = Document::parse(
            "mark 3 [ /Title (Doc) /DOCINFO pdfmark << /x 1 cleartomark 2 ] 0 setdash showpage",
        )
        .expect("marks can be consumed by different operators");
        assert_eq!(
            document.pages[0].ops,
            [
                Op::Unsupported {
                    keyword: "pdfmark".to_string(),
                },
                Op::Setdash {
                    pattern: vec![3.0, 2.0],
                    offset: 0.0,
                },
            ]
        );
    }

    #[test]
    fn balanced_composites_leave_following_operators_intact() {
        let document = Document::parse("[{ showpage } << /x [1] >>] [3 2] 0 setdash showpage")
            .expect("balanced composites");
        assert_eq!(
            document.pages,
            [Page::new(vec![Op::Setdash {
                pattern: vec![3.0, 2.0],
                offset: 0.0,
            }])]
        );
    }

    #[test]
    fn parses_the_drawing_subset_into_typed_ops() {
        let document = Document::parse(concat!(
            "%!PS-Adobe-3.0 EPSF-3.0\n",
            "%%BoundingBox: 0 0 100 100\n",
            "/Helvetica findfont 12 scalefont setfont\n",
            "1 0 0 setrgbcolor\n",
            "2 setlinewidth [5 3] 1 setdash\n",
            "gsave 10 20 translate 2 2 scale 0 0 moveto 10 0 lineto 1 2 3 4 5 6 curveto\n",
            "newpath 10 10 moveto 90 10 lineto 90 90 lineto closepath fill stroke showpage\n",
            "(Hello) show\n",
        ))
        .expect("the fixture parses");
        assert_eq!(document.header.bounding_box, Some([0.0, 0.0, 100.0, 100.0]));
        assert_eq!(document.pages.len(), 2);
        let ops = &document.pages[0].ops;
        assert_eq!(
            ops[..6],
            [
                Op::Findfont {
                    name: "Helvetica".to_string()
                },
                Op::Scalefont { size: 12.0 },
                Op::Setfont,
                Op::Setrgbcolor {
                    red: 1.0,
                    green: 0.0,
                    blue: 0.0
                },
                Op::Setlinewidth { width: 2.0 },
                Op::Setdash {
                    pattern: vec![5.0, 3.0],
                    offset: 1.0
                },
            ]
        );
        assert!(ops.contains(&Op::Gsave));
        assert!(ops.contains(&Op::Fill));
        assert!(ops.contains(&Op::Stroke));
        assert_eq!(
            document.pages[1].ops,
            vec![Op::Show {
                text: b"Hello".to_vec()
            }]
        );
    }

    #[test]
    fn serializes_ops_and_round_trips_through_parse() {
        let source = concat!(
            "%!PS-Adobe-3.0\n",
            "%%BoundingBox: 0 0 100 50\n",
            "1 0 0 setrgbcolor\n",
            "newpath 10 20 moveto 40 20 lineto 40 40 lineto closepath fill\n",
            "0.5 setgray 2 setlinewidth [4 2] 0 setdash\n",
            "[0.5 0 0 1 10 20] concat\n",
            "/Helvetica findfont 12 scalefont setfont (Hi) show\n",
            "showpage\n",
        );
        let document = Document::parse(source).expect("fixture parses");
        let emitted = document.to_source();
        let reparsed = Document::parse(&document.to_source_string().unwrap()).expect("reparses");
        assert_eq!(reparsed.pages, document.pages);
        assert_eq!(reparsed.header.bounding_box, document.header.bounding_box);
        // Emitting twice is a fixed point.
        assert_eq!(reparsed.to_source(), emitted);
    }
}
