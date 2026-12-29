//! Scan a procedure as one composite without executing it.

use super::{unsupported, Lexer, ProgramError, TokenKind};

impl Lexer<'_> {
    // Leave all braces in the token stream, including unmatched openers at
    // EOF, so the page parser can report the original delimiter locations.
    pub(super) fn scan_procedure(&mut self) -> Result<(), ProgramError> {
        let mut depth = 1usize;
        while let Some(token) = self.scan_next()? {
            match (token.kind, token.value.as_slice()) {
                (TokenKind::Operator, b"currentfile") => return Err(unsupported(token.position())),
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
