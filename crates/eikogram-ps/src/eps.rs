//! Encapsulated PostScript (EPS) and Illustrator (`.ai`) files as a container: what a file is,
//! where its PostScript and its previews are, and what its header comments say, without running
//! its program.
//!
//! The layer is ported from the dependency-free `craft-eps` crate of `craft-libs`
//! (`crates/eps`, commit `f8b339fc4a1ce9ad96d4361479ec1b517476a1c5`), Copyright (c) 2026 ArtCraft
//! Team and the craft-libs contributors, licensed under MIT OR Apache-2.0 (see `NOTICE` in this
//! crate for the licence texts and provenance). The port keeps the upstream behaviour and limits;
//! arithmetic and indexing were rewritten to the crate's panic-free lint gate and public items
//! carry the crate's documentation.
//!
//! # What the module provides
//!
//! - [`sniff`] and [`is_eps`]: EPS (with a binary header, or a first line `%!PS-Adobe-… EPSF-…`),
//!   plain PostScript or PDF, and whether it is an Illustrator file (PostScript-based or
//!   PDF-based).
//! - [`sections`] and [`wrap`]: the binary header ("DOS EPS") that puts a TIFF or Windows
//!   metafile preview beside the PostScript, read and written. [`postscript_section`] reads a
//!   PostScript program even when a separate preview range is damaged.
//! - [`Comments`]: the DSC header comments, with the bounding box also when it is `(atend)`.
//! - [`epsi`]: the device-independent preview bitmap in `%%BeginPreview` comments.
//! - [`ascii85`]: the ASCII85 data encoding, both ways, and decoded as it is read.
//! - [`ai_lex`] and [`ai_stream`]: the tokens of `.ai` editing data, from a byte slice or read
//!   from a stream with a limit on each token.
//! - [`embedded_font_programs`]: the Type 1 and CFF font programs embedded in PostScript source.
//! - [`simple_rectangles`]: solid rectangle fills read from the restricted PostScript subset
//!   some simple EPS previews use.
//! - [`postscript`]: bounded PostScript lexical and VM primitives for EPS programs.
//! - [`crate::Document::parse_eps`]: the crate's page model parsed from the PostScript section of
//!   an EPS file (plain or behind a DOS EPS binary header).
//!
//! # Clean room
//!
//! Written from Adobe's published specifications only: the PostScript Language Document
//! Structuring Conventions 3.0 (Technical Note 5001), the Encapsulated PostScript File Format
//! Specification 3.0 (Technical Note 5002, which defines the binary header and the EPSI preview),
//! and the PostScript Language Reference, third edition (ASCII85). The Illustrator markers are
//! the header comments the Adobe Illustrator File Format Specification, version 7.0 (1998),
//! documents (listed by PRONOM at <https://www.nationalarchives.gov.uk/PRONOM/fmt/423>), and the
//! `PieceInfo` key names PDF-based files carry in plain sight. No Adobe application was run or
//! used as an oracle, no Adobe prolog or other Adobe-authored PostScript is included, and no
//! GPL, LGPL or AGPL code (Ghostscript, Inkscape, Scribus…) was read. The test files are written
//! by hand in the tests.
//!
//! # Limits
//!
//! The header is read from the first 64 KiB of the PostScript and a deferred bounding box from
//! the last 64 KiB ([`MAX_HEADER`], [`MAX_TRAILER`]); a bounding box is four finite numbers that
//! make a box of a finite size; the binary header's offsets are checked against the file; an
//! EPSI preview is at most 8192 pixels a side and must have all its samples; [`ascii85::decode`]
//! takes the most bytes it may produce; a PDF is scanned for the Illustrator keys in its first
//! and last mebibyte ([`MAX_PDF_SCAN`]); [`ai_stream::Lexer`] reads at most its token limit, plus
//! one byte that tells the end of the stream from a token that goes on, past the start of a token
//! and holds 1,032 bytes before it ([`ai_stream::LOOKBEHIND`]), and [`ascii85::Decoder`] stops
//! reading when its output passes the most bytes it may produce. Each limit has a test. There is
//! no `unsafe`, and nothing panics outside tests.
//!
//! # Difference from the crate's Ruby-parity DSC header
//!
//! [`Comments`] is a bounded raw-byte scan of an EPS container: it accepts `\r` line endings,
//! respects `(atend)` trailer boxes outside embedded documents and keeps the first of a comment
//! given twice. The crate's [`crate::dsc::Header`] is the Ruby `AstBuilder` parity parser over
//! the token stream. [`Comments::from_header`] converts an already parsed
//! [`crate::dsc::Header`] into `Comments` without scanning the bytes again.

pub mod ai_lex;
pub mod ai_stream;
pub mod ascii85;
mod container;
mod dsc;
mod embedded;
pub mod postscript;
mod preview;
mod rectangles;

pub use container::{postscript_section, sections, wrap, Sections, DOS_HEADER, DOS_MAGIC};
pub use dsc::{Comments, MAX_EXTENDED_HEADER, MAX_HEADER, MAX_TRAILER};
pub use embedded::{embedded_font_programs, EmbeddedFontProgram};
pub use preview::{epsi, Bitmap, MAX_EPSI};
pub use rectangles::{
    simple_rectangles, Rectangle, MAX_SIMPLE_RECTANGLES, MAX_SIMPLE_RECTANGLE_SAVE_DEPTH,
    MAX_SIMPLE_RECTANGLE_TOKENS,
};

use std::fmt;

/// Why a file could not be read or written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The binary header points outside the file, or is cut short.
    OutsideFile,
    /// A section is too large for the binary header's 32-bit offsets (4 GiB).
    TooLarge,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutsideFile => f.write_str("the EPS preview header points outside the file"),
            Self::TooLarge => {
                f.write_str("the file is too large for an EPS preview header (4 GiB)")
            }
        }
    }
}

impl std::error::Error for Error {}

/// The format of a file, by its first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Encapsulated PostScript: a binary preview header, or a first line
    /// `%!PS-Adobe-… EPSF-…`.
    Eps,
    /// A PostScript program that is not encapsulated (`%!`).
    PostScript,
    /// A PDF (`%PDF-`).
    Pdf,
}

/// What [`sniff`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sniffed {
    /// The format of the bytes.
    pub kind: Kind,
    /// An Illustrator file. PostScript-based (the legacy `.ai` format, or an Illustrator EPS): its
    /// header has `%AI…` comments or names Illustrator as its creator. PDF-based (`.ai` since
    /// version 9): the PDF names the `AIPrivateData` or `AIPDFPrivateData` of its editing copy
    /// within [`MAX_PDF_SCAN`] bytes of its start or end, which is a hint, not proof: only a PDF
    /// reader can look in the first page's `PieceInfo`, and an object stream hides it from here.
    pub illustrator: bool,
}

/// Bytes of a PDF's start and of its end scanned for the Illustrator private data keys.
pub const MAX_PDF_SCAN: usize = 1 << 20;

/// What `bytes` are, or `None` for anything but EPS, PostScript and PDF. File names never count:
/// a `.ai` file is told from a `.eps` or `.pdf` by its content.
pub fn sniff(bytes: &[u8]) -> Option<Sniffed> {
    if bytes.starts_with(b"%PDF-") {
        let head = bytes.get(..MAX_PDF_SCAN).unwrap_or(bytes);
        let tail = bytes
            .get(bytes.len().saturating_sub(MAX_PDF_SCAN)..)
            .unwrap_or(bytes);
        let private = |hay: &[u8]| {
            [&b"/AIPrivateData"[..], b"/AIPDFPrivateData"]
                .iter()
                .any(|key| hay.windows(key.len()).any(|w| w == *key))
        };
        return Some(Sniffed {
            kind: Kind::Pdf,
            illustrator: private(head) || private(tail),
        });
    }
    if bytes.starts_with(&DOS_MAGIC) {
        // A header that points outside the file is still an EPS file, one that can't be read.
        let illustrator = sections(bytes).is_ok_and(|s| Comments::read(s.postscript).illustrator);
        return Some(Sniffed {
            kind: Kind::Eps,
            illustrator,
        });
    }
    if !bytes.starts_with(b"%!") {
        return None;
    }
    let first = bytes
        .split(|b| matches!(b, b'\n' | b'\r'))
        .next()
        .unwrap_or_default();
    let encapsulated = first.starts_with(b"%!PS-Adobe") && first.windows(4).any(|w| w == b"EPSF");
    Some(Sniffed {
        kind: if encapsulated {
            Kind::Eps
        } else {
            Kind::PostScript
        },
        illustrator: Comments::read(bytes).illustrator,
    })
}

/// An EPS file (plain, or with a binary header)?
pub fn is_eps(bytes: &[u8]) -> bool {
    sniff(bytes).is_some_and(|s| s.kind == Kind::Eps)
}

/// Why [`crate::Document::parse_eps`] could not parse an EPS file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EpsDocumentError {
    /// The DOS EPS binary header's PostScript section points outside the file or is cut short.
    Container(Error),
    /// The PostScript section did not parse as PostScript.
    Parse(crate::ParseError),
}

impl fmt::Display for EpsDocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Container(error) => write!(f, "the EPS container is damaged: {error}"),
            Self::Parse(error) => write!(f, "the EPS PostScript section did not parse: {error}"),
        }
    }
}

impl std::error::Error for EpsDocumentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Container(error) => Some(error),
            Self::Parse(error) => Some(error),
        }
    }
}

impl From<Error> for EpsDocumentError {
    fn from(error: Error) -> Self {
        Self::Container(error)
    }
}

impl From<crate::ParseError> for EpsDocumentError {
    fn from(error: crate::ParseError) -> Self {
        Self::Parse(error)
    }
}

impl crate::Document {
    /// Parses the PostScript section of an EPS file, plain or behind a DOS EPS binary header.
    ///
    /// The PostScript section is read with [`postscript_section`], so a damaged preview range
    /// does not prevent a reader from using a valid program section. A binary header whose
    /// PostScript range points outside the file is an [`Error::OutsideFile`] error. The section
    /// is then parsed with [`crate::Document::parse_bytes`], including any inline `currentfile`
    /// data.
    ///
    /// # Errors
    ///
    /// Returns [`Error::OutsideFile`] for a damaged DOS EPS binary header whose PostScript
    /// section is outside the file and the same [`crate::ParseError`] as
    /// [`crate::Document::parse_bytes`] for the PostScript section.
    ///
    /// # Example
    ///
    /// ```
    /// use eikogram_ps::{eps, Document};
    ///
    /// let eps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 10 10\nnewpath\nshowpage\n";
    /// let document = Document::parse_eps(eps).expect("plain EPS parses");
    /// assert_eq!(document.header.bounding_box, Some([0.0, 0.0, 10.0, 10.0]));
    /// assert!(eps::is_eps(eps));
    /// ```
    pub fn parse_eps(bytes: &[u8]) -> Result<Self, EpsDocumentError> {
        let postscript = postscript_section(bytes).map_err(EpsDocumentError::Container)?;
        Self::parse_bytes(postscript).map_err(EpsDocumentError::Parse)
    }
}

#[cfg(test)]
mod hostile;
#[cfg(test)]
mod tests;
