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

//! PostScript tokenizer/parser — Rust port of the Ruby
//! `lib/postscript/source/{lexer,ast_builder}.rb` pair.
//!
//! PARITY GATE: this crate replaces the pure-Ruby lexer only when it
//! reproduces the Ruby lexer's token stream byte-for-byte across the
//! postscript gem's spec corpus (149 examples) and the postsvg
//! consumption path. Until then the gem's hand-written lexer is the
//! fallback (see eikogram/eikogram-postscript-ruby#4).

pub mod dsc;
pub mod lexer;
pub mod serialize;
pub mod token;
pub mod vocabulary;

pub use lexer::{tokenize, LexError};
pub use token::{Token, TokenKind};

#[cfg(test)]
extern crate self as eikogram_postscript_core;

#[cfg(test)]
#[path = "../../../fuzz/replay.rs"]
mod fuzz_replay;
