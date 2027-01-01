#![cfg_attr(
    not(test),
    deny(
        clippy::panic,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects
    )
)]
#![deny(missing_docs)]

//! The eikogram PostScript crate: the published face of the eikogram-ps
//! engine. It combines the PostScript tokenizer/parser that produces the token
//! stream, the Document Structuring Conventions (DSC) header parser, the
//! operator vocabulary lookup and the canonical literal serializer with the
//! typed PostScript page model ([`model`]) and its Eikogram Drawing Model
//! projection ([`eikogram`], which implements `eikogram::ToDrawing` and
//! `eikogram::FromDrawing` for [`Document`]).
//!
//! The dependency-free EPS/AI container layer lives in [`eps`]: file sniffing,
//! DOS EPS binary header sections, bounded DSC header comments, EPSI previews,
//! ASCII85 data, Illustrator editing-data lexers, embedded font programs and
//! simple rectangles. [`Document::parse_eps`] parses the PostScript section of
//! an EPS file and [`dsc::Header::eps_comments`] bridges the token-stream DSC
//! header to the container comments.
//!
//! # EPS interpreter (feature `read`)
//!
//! With the optional `read` feature (also enabled by `interp`), the `read`
//! module is the PostScript interpreter ported from `craft-libs` `crates/ps`
//! (craft-ps; see `NOTICE`): `read::eps_to_pdf` runs an EPS file and writes
//! what it paints as a one-page PDF of its bounding box, keeping vectors, CMYK
//! and spot colours; `read::Limits` bounds one conversion's steps and memory;
//! and `read::Converted::warnings` reports operators and features the program
//! used that were not drawn. With the `drawing` feature,
//! `read::eps_to_drawing` projects the converted page into the Eikogram
//! Drawing Model through `eikogram-pdf` and returns a [`ProjectedDrawing`]
//! with a loud `LossReport`.
//!
//! # Tokenizer and parser
//!
//! The tokenizer/parser is the Rust port of the Ruby
//! `lib/postscript/source/{lexer,ast_builder}.rb` pair.
//!
//! PARITY GATE: the native tokenizer replaces the pure-Ruby lexer only when it
//! reproduces the Ruby lexer's token stream byte-for-byte across the
//! eikogram-ps gem's spec corpus (149 examples) and the postsvg
//! consumption path. Until then the gem's hand-written lexer is the
//! fallback (see eikogram/eikogram-ps-ruby#4).
//!
//! # API stability
//!
//! The crate follows semantic versioning. Covered: the names, signatures and
//! documented behaviour of every public module, function, type, field and
//! variant. [`TokenKind`], [`LexError`],
//! [`serialize::NonFiniteNumber`], [`dsc::Header`] and [`dsc::DscCounts`]
//! are `#[non_exhaustive]`: a minor release may add a variant or field, so
//! match them with a wildcard arm and build them through their constructors
//! or `Default` rather than with struct literals. [`Token`] stays exhaustive
//! so callers can build tokens for [`serialize::serialize`].
//!
//! ```
//! use eikogram_ps::{dsc::Header, LexError, TokenKind};
//!
//! let error = LexError::new("unexpected '>'", (1, 2));
//! assert_eq!(error.source_position, (1, 2));
//! let mut header = Header::default();
//! header.title = Some(b"page".to_vec());
//! let bracket = |kind: TokenKind| match kind {
//!     TokenKind::ArrayOpen | TokenKind::ArrayClose => true,
//!     _ => false,
//! };
//! assert!(bracket(TokenKind::ArrayOpen));
//! ```
//!
//! An exhaustive match without a wildcard arm does not compile:
//!
//! ```compile_fail
//! use eikogram_ps::TokenKind;
//!
//! fn name(kind: TokenKind) -> &'static str {
//!     match kind {
//!         TokenKind::Number => "number",
//!         TokenKind::Operator => "operator",
//!         TokenKind::Name => "name",
//!         TokenKind::ArrayOpen => "array open",
//!         TokenKind::ArrayClose => "array close",
//!         TokenKind::ProcOpen => "procedure open",
//!         TokenKind::ProcClose => "procedure close",
//!         TokenKind::DictOpen => "dictionary open",
//!         TokenKind::DictClose => "dictionary close",
//!         TokenKind::String => "string",
//!         TokenKind::HexString => "hex string",
//!         TokenKind::Dsc => "DSC",
//!     }
//! }
//! ```
//!
//! Nor does a struct literal for a non-exhaustive struct:
//!
//! ```compile_fail
//! let error = eikogram_ps::LexError {
//!     message: String::new(),
//!     source_position: (0, 0),
//! };
//! ```
//!
//! Not covered: the exact text of lexer error messages beyond matching the
//! pinned Ruby lexer, the contents of the embedded operator vocabulary
//! (it follows the pinned Ruby gem's data), `Debug` output, and items hidden
//! from the documentation. The C ABI of `eikogram-ps-ffi` is
//! versioned on its own and is defined by its generated header.
//!
//! # Conformance lens
//!
//! [`conform`] is the Rust conformance lens: it validates PostScript/EPS
//! source bytes against the grammar, the operator vocabulary's language
//! levels and the vocabulary's known names, and returns the diagnostics-v1
//! report model from `eikogram::diagnostics` (enabled by the `diagnostics`
//! feature of the `eikogram` dependency). Its producer is `eikogram-ps` and
//! its profiles are `postscript-level-1`, `postscript-level-2` and
//! `postscript-level-3`, mirroring the Ruby gem's embedded lens.

pub mod conform;
pub mod dsc;
pub mod eps;
// The page model and its projection predate the panic-free lint gate that
// covers the tokenizer/parser, DSC, serializer and vocabulary modules.
#[allow(
    missing_docs,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]
pub mod eikogram;
pub mod lexer;
#[allow(
    missing_docs,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]
pub mod model;
#[cfg(feature = "read")]
#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
pub mod read;
pub mod serialize;
pub mod token;
pub mod vocabulary;

pub use crate::eikogram::{
    document_to_drawing, document_to_postscript, drawing_to_document, drawing_to_postscript,
    page_to_drawing, postscript_to_drawing, LoweredDocument, ProjectedDrawing,
};
pub use crate::model::{Document, Op, Page, ParseError};
pub use lexer::{tokenize, LexError};
pub use token::{Token, TokenKind};

#[cfg(test)]
extern crate self as eikogram_ps;

#[cfg(test)]
#[path = "../../../fuzz/replay.rs"]
mod fuzz_replay;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_postscript_program_tokenizes() {
        let tokens = tokenize("%!PS-Adobe-3.0\n100 200 moveto\n").expect("the program tokenizes");
        assert!(!tokens.is_empty());
    }
}
