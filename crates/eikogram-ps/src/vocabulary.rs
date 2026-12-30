//! Operator language levels exported from the pinned Ruby gem vocabulary.
//!
//! The data is embedded at compile time; lookup needs no filesystem or Ruby.
//! See `data/README.adoc` for regeneration and upstream verification.

const OPERATORS: &str = include_str!("../data/operators.json");

/// Return the minimum language level of an operator, or `None` for an unknown
/// name. Names are case-sensitive and must not include a leading `/`.
pub fn level(name: &str) -> Option<u8> {
    // vocabulary.rb guarantees canonical JSON: one entry per line, printable
    // ASCII names without escapes, and integer levels 1..=3. This is a reader
    // for that generated format, not a general-purpose JSON parser.
    OPERATORS.lines().find_map(|line| {
        let (keyword, value) = line.trim().strip_prefix('"')?.split_once("\": ")?;
        if keyword == name {
            value.trim_end_matches(',').parse().ok()
        } else {
            None
        }
    })
}
