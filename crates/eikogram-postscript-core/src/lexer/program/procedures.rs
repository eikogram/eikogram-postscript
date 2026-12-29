//! Track indirect file reads without executing PostScript or inferring a
//! payload length. Definitions and loads are inert until a consumer runs.

use std::collections::{HashMap, HashSet};

use super::{unsupported, LexError, Lexer, Position, ProgramError, Token, TokenKind};

// Indices into the existing token stream, excluding the opening brace.
#[derive(Clone, Copy)]
pub(super) struct Body {
    start: usize,
    end: usize,
}

#[derive(Default)]
pub(super) struct Procedures {
    definitions: Definitions,
    pub(super) operands: Vec<Operand>,
}

#[derive(Default)]
struct Definitions {
    named: HashMap<Vec<u8>, Body>,
    has_file: bool,
    // Repeated calls to drawing procedures need not rescan their bodies.
    inert: HashSet<usize>,
}

// Keep only operands relevant to procedure definitions and consumers.
// An operator with unknown stack effects ends the known operand suffix.
pub(super) enum Operand {
    Name(Vec<u8>),
    Procedure(Body),
    Count(usize),
    Flag(bool),
    Other,
}

impl Procedures {
    pub(super) fn push_source(&mut self, body: Option<Body>) {
        self.operands
            .push(body.map_or(Operand::Other, Operand::Procedure));
    }

    // Retain all tokens for the model's brace validation, including at EOF.
    pub(super) fn scan_body(&mut self, lexer: &mut Lexer<'_>) -> Result<Body, LexError> {
        let start = lexer.tokens.len();
        let mut depth = 1usize;
        while let Some(token) = lexer.scan_next()? {
            match (token.kind, token.value.as_slice()) {
                (TokenKind::ProcOpen, _) => depth = depth.saturating_add(1),
                (TokenKind::ProcClose, _) => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                (TokenKind::Operator, b"currentfile") => self.definitions.has_file = true,
                _ => {}
            }
        }
        Ok(Body {
            start,
            end: lexer.tokens.len(),
        })
    }

    pub(super) fn reads_file(&mut self, body: Body, tokens: &[Token]) -> bool {
        self.definitions.reader(body, tokens).is_some()
    }
}

impl Definitions {
    // Resolve calls at use time so a wrapper can precede its reader or
    // refer to a redefined name. Visit each body at most once per lookup,
    // even when the definitions are mutually recursive.
    fn reader(&mut self, body: Body, tokens: &[Token]) -> Option<Position> {
        if !self.has_file || self.inert.contains(&body.start) {
            return None;
        }
        let mut pending = vec![body];
        let mut seen = HashSet::new();
        while let Some(body) = pending.pop() {
            if self.inert.contains(&body.start) || !seen.insert(body.start) {
                continue;
            }
            let mut literal = None;
            for token in tokens.get(body.start..body.end)? {
                let name = match (token.kind, token.value.as_slice()) {
                    (TokenKind::Dsc, _) => continue,
                    (TokenKind::Name, name) => {
                        literal = Some(name);
                        continue;
                    }
                    (TokenKind::Operator, b"currentfile") => return Some(token.position()),
                    (TokenKind::Operator, b"load" | b"cvx") => literal,
                    (TokenKind::Operator, name) => Some(name),
                    _ => None,
                };
                if let Some(callee) = name.and_then(|name| self.named.get(name)) {
                    pending.push(*callee);
                }
                literal = None;
            }
        }
        self.inert.extend(seen);
        None
    }
}

impl Procedures {
    // Return a loaded source to the surrounding dictionary or array.
    pub(super) fn observe(
        &mut self,
        token: &Token,
        tokens: &[Token],
    ) -> Result<Option<Body>, ProgramError> {
        use Operand::*;
        let stack = &mut self.operands;
        match (token.kind, token.value.as_slice()) {
            (TokenKind::Name, name) => stack.push(Name(name.to_vec())),
            (TokenKind::Number, bytes) => {
                let count = std::str::from_utf8(bytes).ok().and_then(|s| s.parse().ok());
                stack.push(count.map_or(Other, Count));
            }
            (TokenKind::Operator, b"true" | b"false") => stack.push(Flag(token.value == b"true")),
            (TokenKind::Operator, b"bind" | b"readonly" | b"executeonly") => {}
            (TokenKind::Operator, b"cvx") if !matches!(stack.last(), Some(Name(_))) => {}
            (TokenKind::Operator, b"pop") => {
                stack.pop();
            }
            (TokenKind::Operator, b"def") => {
                let value = stack.pop();
                if let Some(Name(name)) = stack.pop() {
                    if let Some(Procedure(body)) = value {
                        self.definitions.named.insert(name, body);
                        self.definitions.inert.clear();
                    } else if self.definitions.named.remove(&name).is_some() {
                        self.definitions.inert.clear();
                    }
                }
            }
            (TokenKind::Operator, b"load" | b"cvx") => {
                let body = match stack.pop() {
                    Some(Name(name)) => self.definitions.named.get(&name).copied(),
                    _ => None,
                };
                self.push_source(body);
                return Ok(body);
            }
            (TokenKind::Operator, op) => {
                let direct = self.definitions.named.get(op).copied();
                let sources = consumed(op, &self.operands);
                let bodies = sources.iter().filter_map(|value| match value {
                    Procedure(body) => Some(*body),
                    _ => None,
                });
                if let Some(at) = direct
                    .into_iter()
                    .chain(bodies)
                    .find_map(|body| self.definitions.reader(body, tokens))
                {
                    return Err(unsupported(at));
                }
                self.operands.clear();
            }
            _ => stack.push(Other),
        }
        Ok(None)
    }
}

fn consumed<'a>(op: &[u8], operands: &'a [Operand]) -> &'a [Operand] {
    use Operand::*;
    match (op, operands) {
        (b"colorimage", [sources @ .., Flag(planar), Count(count)]) => {
            let n = if *planar { *count } else { 1 };
            sources
                .get(sources.len().saturating_sub(n)..)
                .unwrap_or_default()
        }
        (b"repeat", [.., body @ Procedure(_), Count(_)]) => std::slice::from_ref(body),
        (b"image" | b"imagemask" | b"colorimage" | b"exec" | b"repeat", [.., body]) => {
            std::slice::from_ref(body)
        }
        _ => &[],
    }
}
