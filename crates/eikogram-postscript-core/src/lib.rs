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

//! PostScript tokenizer/parser — Rust port of the Ruby
//! `lib/postscript/source/{lexer,ast_builder}.rb` pair.
//!
//! PARITY GATE: this crate replaces the pure-Ruby lexer only when it
//! reproduces the Ruby lexer's token stream byte-for-byte across the
//! postscript gem's spec corpus (149 examples) and the postsvg
//! consumption path. Until then the gem's hand-written lexer is the
//! fallback (see eikogram/eikogram-postscript-ruby#4).
//!
//! # API stability
//!
//! From 1.0 this crate follows semantic versioning. Covered: the names,
//! signatures and documented behaviour of every public module, function,
//! type, field and variant. [`TokenKind`], [`LexError`],
//! [`serialize::NonFiniteNumber`], [`dsc::Header`] and [`dsc::DscCounts`]
//! are `#[non_exhaustive]`: a minor release may add a variant or field, so
//! match them with a wildcard arm and build them through their constructors
//! or `Default` rather than with struct literals. [`Token`] stays exhaustive
//! so callers can build tokens for [`serialize::serialize`].
//!
//! ```
//! use eikogram_postscript_core::{dsc::Header, LexError, TokenKind};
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
//! use eikogram_postscript_core::TokenKind;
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
//! let error = eikogram_postscript_core::LexError {
//!     message: String::new(),
//!     source_position: (0, 0),
//! };
//! ```
//!
//! Not covered: the exact text of lexer error messages beyond matching the
//! pinned Ruby lexer, the contents of the embedded operator vocabulary
//! (it follows the pinned Ruby gem's data), `Debug` output, and items hidden
//! from the documentation. The C ABI of `eikogram-postscript-ffi` is
//! versioned on its own and is defined by its generated header.

pub mod dsc;
pub mod lexer;
pub mod serialize;
pub mod token;
pub mod vocabulary;

pub use lexer::{tokenize, tokenize_bytes, LexError, LexErrorKind};
pub use token::{Token, TokenKind};

#[cfg(test)]
extern crate self as eikogram_postscript_core;

#[cfg(test)]
#[path = "../../../fuzz/replay.rs"]
mod fuzz_replay;
