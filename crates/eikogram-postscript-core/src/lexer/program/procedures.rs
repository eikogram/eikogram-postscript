//! Track indirect file reads without executing PostScript or inferring a
//! payload length. Definitions and loads are inert until a consumer runs.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::{unsupported, LexError, Lexer, Position, ProgramError, Token, TokenKind};

// dup and dictionary aliases share the spelling, even for long names.
type Key = Rc<[u8]>;

// Indices into the existing token stream, excluding the opening brace.
#[derive(Clone, Copy, PartialEq, Eq)]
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
    // Dictionary zero is the document scope. Other dictionaries use the
    // token index at which they were constructed, so aliases share updates.
    dictionaries: HashMap<usize, HashMap<Key, Operand>>,
    scopes: Vec<usize>,
    has_file: bool,
    // Repeated calls to drawing procedures need not rescan their bodies.
    inert: HashSet<usize>,
    // Reverse edges include calls to names that have yet to be defined.
    callers: HashMap<Key, HashSet<usize>>,
    aliases: HashMap<usize, HashSet<(usize, Key)>>,
}

// Keep only operands relevant to procedure definitions and consumers.
// An operator with unknown stack effects ends the known operand suffix.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Operand {
    Name(Key),
    Procedure(Body),
    Dictionary(usize),
    Count(usize),
    Flag(bool),
    Other,
}

impl Procedures {
    pub(super) fn close_dictionary(&mut self, id: usize) -> Operand {
        let mut values = std::mem::take(&mut self.operands).into_iter();
        while let (Some(key), Some(value)) = (values.next(), values.next()) {
            if let Operand::Name(name) = key {
                self.definitions.bind(id, name, value);
            }
        }
        Operand::Dictionary(id)
    }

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
    fn current(&self) -> usize {
        self.scopes.last().copied().unwrap_or(0)
    }

    fn get(&self, id: usize, name: &[u8]) -> Option<&Operand> {
        self.dictionaries.get(&id)?.get(name)
    }

    fn lookup(&self, name: &[u8]) -> Option<&Operand> {
        self.scopes
            .iter()
            .rev()
            .chain([&0])
            .find_map(|id| self.get(*id, name))
    }

    fn scope_changed(&mut self, id: usize) {
        if self.inert.is_empty() {
            return;
        }
        if let Some(dict) = self.dictionaries.get(&id) {
            let changed: Vec<_> = dict
                .keys()
                .filter(|key| self.callers.contains_key(*key))
                .cloned()
                .collect();
            for name in changed {
                self.invalidate(&name);
            }
        }
    }

    fn bind(&mut self, id: usize, name: Key, value: Operand) {
        let dictionary = self.dictionaries.entry(id).or_default();
        if dictionary.get(&name) == Some(&value) {
            return;
        }
        if let Some(Operand::Procedure(old)) = dictionary.remove(&name) {
            if let Some(names) = self.aliases.get_mut(&old.start) {
                names.remove(&(id, name.clone()));
            }
        }
        if let Operand::Procedure(body) = value {
            self.aliases
                .entry(body.start)
                .or_default()
                .insert((id, name.clone()));
        }
        dictionary.insert(name.clone(), value);
        self.invalidate(&name);
    }

    // Only callers of the changed name and their callers can have become
    // readers. Removing each cached result once also terminates cycles.
    fn invalidate(&mut self, name: &[u8]) {
        let Some(callers) = self.callers.remove(name) else {
            return;
        };
        let mut pending: Vec<_> = callers.into_iter().collect();
        while let Some(start) = pending.pop() {
            if self.inert.remove(&start) {
                for (_, alias) in self.aliases.get(&start).into_iter().flatten() {
                    if let Some(callers) = self.callers.remove(alias) {
                        pending.extend(callers);
                    }
                }
            }
        }
    }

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
            #[cfg(test)]
            BODY_SCANS.with(|count| count.set(count.get() + 1));
            let mut previous = None;
            let mut dictionary = None;
            for token in tokens.get(body.start..body.end)? {
                if token.kind == TokenKind::Dsc {
                    continue;
                }
                let prefix = previous.replace(token);
                let literal = prefix
                    .filter(|t| t.kind == TokenKind::Name)
                    .map(|t| t.value.as_slice());
                let (name, scope) = match (token.kind, token.value.as_slice()) {
                    (TokenKind::Name, name) if immediate_name(token, prefix) => (Some(name), None),
                    (TokenKind::Name, _) => continue,
                    (TokenKind::Operator, b"currentfile") => return Some(token.position()),
                    (TokenKind::Operator, b"currentdict") => {
                        dictionary = Some(self.current());
                        continue;
                    }
                    (TokenKind::Operator, b"userdict") => {
                        dictionary = Some(0);
                        continue;
                    }
                    (TokenKind::Operator, b"get") => {
                        (literal.filter(|_| dictionary.is_some()), dictionary)
                    }
                    (TokenKind::Operator, b"load" | b"cvx") => (literal, None),
                    (TokenKind::Operator, name) => (Some(name), None),
                    _ => (None, None),
                };
                dictionary = None;
                if let Some(name) = name {
                    self.callers
                        .entry(name.into())
                        .or_default()
                        .insert(body.start);
                    let value = match scope {
                        Some(id) => self.get(id, name),
                        None => self.lookup(name),
                    };
                    match value {
                        Some(Operand::Procedure(callee)) => pending.push(*callee),
                        Some(Operand::Dictionary(id)) => dictionary = Some(*id),
                        _ => {}
                    }
                }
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
            (TokenKind::Name, name) if immediate_name(token, tokens.iter().rev().nth(1)) => {
                stack.pop(); // the standalone lexer emits an empty name for the first slash
                let value = self.definitions.lookup(name).cloned().unwrap_or(Other);
                return Ok(self.push_loaded(value));
            }
            (TokenKind::Name, name) => stack.push(Name(name.into())),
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
            (TokenKind::Operator, b"dup") => {
                if let Some(value) = stack.last().cloned() {
                    stack.push(value);
                }
            }
            (TokenKind::Operator, b"dict") => {
                stack.pop();
                stack.push(Dictionary(tokens.len()));
            }
            (TokenKind::Operator, b"currentdict") => {
                stack.push(Dictionary(self.definitions.current()))
            }
            (TokenKind::Operator, b"userdict") => stack.push(Dictionary(0)),
            (TokenKind::Operator, b"begin") => {
                if let Some(Dictionary(id)) = stack.pop() {
                    self.definitions.scopes.push(id);
                    self.definitions.scope_changed(id);
                }
            }
            (TokenKind::Operator, b"end") => {
                if let Some(id) = self.definitions.scopes.pop() {
                    self.definitions.scope_changed(id);
                }
            }
            (TokenKind::Operator, b"def") => {
                if let (Some(value), Some(Name(name))) = (stack.pop(), stack.pop()) {
                    self.definitions
                        .bind(self.definitions.current(), name, value);
                }
            }
            (TokenKind::Operator, b"put") => {
                if let (Some(value), Some(Name(name)), Some(Dictionary(id))) =
                    (stack.pop(), stack.pop(), stack.pop())
                {
                    self.definitions.bind(id, name, value);
                }
            }
            (TokenKind::Operator, b"get") => {
                let value = match (stack.pop(), stack.pop()) {
                    (Some(Name(name)), Some(Dictionary(id))) => self.definitions.get(id, &name),
                    _ => None,
                };
                return Ok(self.push_loaded(value.cloned().unwrap_or(Other)));
            }
            (TokenKind::Operator, b"load" | b"cvx") => {
                let value = match stack.pop() {
                    Some(Name(name)) => self.definitions.lookup(&name),
                    _ => None,
                };
                return Ok(self.push_loaded(value.cloned().unwrap_or(Other)));
            }
            (TokenKind::Operator, op) => {
                let direct = match self.definitions.lookup(op) {
                    Some(Procedure(body)) => Some(*body),
                    Some(value) => {
                        stack.push(value.clone());
                        return Ok(None);
                    }
                    None => None,
                };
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

    fn push_loaded(&mut self, value: Operand) -> Option<Body> {
        let body = match value {
            Operand::Procedure(body) => Some(body),
            _ => None,
        };
        self.operands.push(value);
        body
    }
}

fn immediate_name(token: &Token, previous: Option<&Token>) -> bool {
    previous.is_some_and(|prefix| {
        prefix.kind == TokenKind::Name
            && prefix.value.is_empty()
            && prefix.line == token.line
            && prefix.column.saturating_add(1) == token.column
    })
}

fn consumed<'a>(op: &[u8], operands: &'a [Operand]) -> &'a [Operand] {
    use Operand::*;
    match (op, operands) {
        (b"if", [.., Flag(false), _]) => &[],
        (b"ifelse", [.., Flag(flag), yes, no]) => {
            std::slice::from_ref(if *flag { yes } else { no })
        }
        (b"ifelse", choices) => choices
            .get(choices.len().saturating_sub(2)..)
            .unwrap_or_default(),
        (b"colorimage", [sources @ .., Flag(planar), Count(count)]) => {
            let n = if *planar { *count } else { 1 };
            sources
                .get(sources.len().saturating_sub(n)..)
                .unwrap_or_default()
        }
        (b"repeat", [.., body @ Procedure(_), Count(_)]) => std::slice::from_ref(body),
        (
            b"image" | b"imagemask" | b"colorimage" | b"exec" | b"repeat" | b"if" | b"loop"
            | b"for" | b"forall" | b"stopped",
            [.., body],
        ) => std::slice::from_ref(body),
        _ => &[],
    }
}

#[cfg(test)]
thread_local! {
    static BODY_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[test]
fn extending_a_call_chain_scans_each_inert_body_once() {
    use std::fmt::Write;

    let mut source =
        String::from("/rd { currentfile 1 string readstring pop } def /p0 { 1 } def\n");
    let n = 256;
    for i in 1..n {
        writeln!(source, "/p{i} {{ p{} }} def p{i}", i - 1).unwrap();
    }
    source.push_str("stroke");
    BODY_SCANS.with(|count| count.set(0));
    let tokens = super::tokenize_program(source.as_bytes()).unwrap();
    assert_eq!(tokens.last().unwrap().value, b"stroke");
    BODY_SCANS.with(|count| assert!(count.get() <= n, "{} scans for {n} bodies", count.get()));
}
