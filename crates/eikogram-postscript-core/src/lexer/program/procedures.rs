//! Scan a procedure as one composite without executing it.

use super::{LexError, Lexer, Position, TokenKind};

impl Lexer<'_> {
    // Leave all braces in the token stream, including unmatched openers at
    // EOF, so the page parser can report the original delimiter locations.
    // Raw tokenization retains file operators. Program decoding rejects
    // them here because the number of procedure calls is unknown.
    pub(in crate::lexer) fn scan_procedure<E: From<LexError>>(
        &mut self,
        currentfile: impl Fn(Position) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut depth = 1usize;
        while let Some(token) = self.scan_next()? {
            match (token.kind, token.value.as_slice()) {
                (TokenKind::Operator, b"currentfile") => currentfile(token.position())?,
                (TokenKind::ProcOpen, _) => depth = depth.saturating_add(1),
                (TokenKind::ProcClose, _) => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}
