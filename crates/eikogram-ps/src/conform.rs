//! # The PostScript conformance lens
//!
//! The conformance lens for PostScript/EPS source, matching the Ruby
//! `eikogram-ps` gem's embedded lens: it checks the grammar, the language
//! level of every operator against the target level and names absent from
//! the operator vocabulary and the program's `def` bindings, and renders the
//! findings as a diagnostics-v1 [`Report`] from [`eikogram::diagnostics`],
//! the same model the Ruby lens returns.
//!
//! The lens is a read-only view over the source bytes: it validates the
//! input through the crate's tokenizer and page parser and never modifies
//! the document.
//!
//! ## Profiles and requirements
//!
//! The lens defines one profile per target language level:
//! `postscript-level-1`, `postscript-level-2` and `postscript-level-3`.
//! Every diagnostic carries a requirement id:
//!
//! | `kind` | requirement id | severity | meaning |
//! |---|---|---|---|
//! | `grammar` | `postscript.grammar.syntax` | error | the source parses as PostScript |
//! | `level` | `postscript.level.operator-available` | error | every operator exists at the target level |
//! | `unknown-name` | `postscript.vocabulary.known-name` | warning | a name is in the vocabulary or bound by `def` |
//!
//! Grammar errors stop validation before the model checks run. Level
//! findings cite the operator's vocabulary entry (the PostScript Language
//! Guide page, or the override record for operators the Guide lacks);
//! grammar findings cite the PLRM profile citation; unknown-name findings
//! have no citations. Unknown-name warnings alone do not make a report
//! invalid.
//!
//! The target level is an explicit 1, 2 or 3, or otherwise the source's own
//! `%%LanguageLevel` DSC header; a missing header, or one outside 1..3,
//! resolves to Level 3. For invalid grammar the profile uses an explicit
//! valid level or Level 3, without consulting the header, as the Ruby lens
//! does.
//!
//! The checks are static and tied to this crate's parser: grammar findings
//! carry the crate lexer/parser messages and byte positions, program text
//! must be UTF-8 (a DOS EPS binary header is not decoded), and the operator
//! vocabulary levels come from this crate's pinned `operators.json`. `def`
//! bindings are recovered from the token stream: names bound anywhere in the
//! program are exempt from unknown-name warnings, and calls to procedures
//! bound in the same scope are not level-checked.
//!
//! ## Example
//!
//! ```
//! use eikogram_ps::conform::{validate, REQUIREMENT_LEVEL};
//!
//! let report = validate(b"0 0 moveto shfill", Some(1));
//! assert!(!report.is_valid());
//! assert_eq!(report.profile.id, "postscript-level-1");
//! let diagnostic = report.diagnostics().first().expect("one finding");
//! assert_eq!(diagnostic.requirement_id, REQUIREMENT_LEVEL);
//! assert_eq!(
//!     diagnostic.message,
//!     "shfill is Level 3; this program targets Level 1"
//! );
//! ```

use std::collections::{BTreeMap, BTreeSet};

use eikogram::diagnostics::{Citation, Diagnostic, Producer, Profile, Report};

use crate::lexer::{tokenize_program, ProgramError};
use crate::token::{Token, TokenKind};
use crate::{vocabulary, Document, ParseError};

/// The producer name written into every report.
pub const PRODUCER_NAME: &str = "eikogram-ps";

/// The requirement id of a grammar finding (`kind` = `grammar`).
pub const REQUIREMENT_GRAMMAR: &str = "postscript.grammar.syntax";

/// The requirement id of a language-level operator finding (`kind` = `level`).
pub const REQUIREMENT_LEVEL: &str = "postscript.level.operator-available";

/// The requirement id of an unknown-name finding (`kind` = `unknown-name`).
pub const REQUIREMENT_UNKNOWN_NAME: &str = "postscript.vocabulary.known-name";

/// The PLRM citation URI carried by every language-level profile.
pub const PLRM_URI: &str = "https://www.adobe.com/products/postscript/pdfs/PLRM.pdf";

const DEFAULT_LEVEL: u8 = 3;
const PROFILE_PREFIX: &str = "postscript-level-";
const ENGINE: &str = "rust";
const LANGUAGE_LEVEL_PREFIX: &[u8] = b"LanguageLevel:";
const CITATIONS_DATA: &str = include_str!("../data/citations.tsv");

/// Validate PostScript/EPS `source` and return a diagnostics-v1 [`Report`].
///
/// `level` is the PostScript language level (1, 2 or 3) the program
/// targets. `None` — or a value outside 1..=3 — uses the source's own
/// `%%LanguageLevel` DSC header, and Level 3 when the header is absent or
/// outside 1..3. A valid explicit level always overrides the header.
///
/// The report names the producer [`PRODUCER_NAME`] at this crate's version
/// (`CARGO_PKG_VERSION`) and the profile `postscript-level-N` for the
/// resolved target level. `valid` is false when
/// a grammar error or a level finding is present; unknown-name warnings do
/// not invalidate the report. Diagnostics are ordered as the Ruby lens
/// orders them: grammar findings (alone, when the grammar fails), then
/// level findings in source order, then unknown-name warnings in first
/// occurrence order.
///
/// Grammar failures stop validation: only the grammar diagnostic is
/// reported, and the profile uses an explicit valid level or Level 3 (the
/// header is not consulted), mirroring the Ruby lens.
///
/// The report carries no timestamp; use [`validate_with_timestamp`] to
/// attach a caller-supplied one. The lens never reads the clock.
///
/// # Example
///
/// ```
/// use eikogram_ps::conform::validate;
///
/// let report = validate(b"0 0 moveto", Some(1));
/// assert!(report.is_valid());
/// assert_eq!(report.profile.id, "postscript-level-1");
/// assert!(report.diagnostics().is_empty());
/// ```
#[must_use]
pub fn validate(source: &[u8], level: Option<u8>) -> Report {
    build_report(source, level)
}

/// Validate `source` at an explicit language `level` (1..=3), equivalent to
/// [`validate`] with `Some(level)`.
#[must_use]
pub fn validate_at_level(source: &[u8], level: u8) -> Report {
    validate(source, Some(level))
}

/// Validate `source` as [`validate`] does and attach `timestamp` when it is
/// supplied.
///
/// `timestamp` is caller-supplied and never defaulted: with `None` the
/// report carries no timestamp. The string is passed through unchanged (the
/// diagnostics-v1 model expects an RFC 3339 timestamp with an offset).
#[must_use]
pub fn validate_with_timestamp(
    source: &[u8],
    level: Option<u8>,
    timestamp: Option<&str>,
) -> Report {
    let report = build_report(source, level);
    match timestamp {
        Some(timestamp) => report.with_timestamp(timestamp),
        None => report,
    }
}

fn build_report(source: &[u8], level: Option<u8>) -> Report {
    if let Err(error) = Document::parse_bytes(source) {
        return grammar_report(source, &error, resolve_target(level, None));
    }
    let tokens = match tokenize_program(source) {
        Ok(tokens) => tokens,
        Err(error) => {
            let error = match error {
                ProgramError::Lex(error) => ParseError::Lex(error),
                ProgramError::UnsupportedInlineData(line, column) => {
                    ParseError::UnsupportedInlineData { line, column }
                }
            };
            return grammar_report(source, &error, resolve_target(level, None));
        }
    };
    let target = resolve_target(level, header_language_level(&tokens));
    let (level_findings, unknown_names) = analyze(&tokens, target);
    let citations = profile_citations(target);
    let mut diagnostics =
        Vec::with_capacity(level_findings.len().saturating_add(unknown_names.len()));
    for finding in level_findings {
        let citation = entry_citation(&finding.keyword, finding.required);
        let message = format!(
            "{} is Level {}; this program targets Level {}",
            finding.keyword, finding.required, target
        );
        let remediation = format!(
            "declare %%LanguageLevel: {} or remove {}",
            finding.required, finding.keyword
        );
        let diagnostic = Diagnostic::error("level", REQUIREMENT_LEVEL, message)
            .with_citations(&[citation])
            .with_remediation(remediation)
            .with_context("keyword", finding.keyword)
            .with_context("required_level", finding.required)
            .with_context("target_level", target);
        diagnostics.push(diagnostic);
    }
    for keyword in unknown_names {
        let message = format!("Unknown name: {keyword}");
        let diagnostic = Diagnostic::warning("unknown-name", REQUIREMENT_UNKNOWN_NAME, message)
            .with_context("keyword", keyword);
        diagnostics.push(diagnostic);
    }
    Report::new(
        Producer::new(PRODUCER_NAME, env!("CARGO_PKG_VERSION")),
        Profile::new(format!("{PROFILE_PREFIX}{target}"), citations),
        diagnostics,
    )
}

fn grammar_report(source: &[u8], error: &ParseError, target: u8) -> Report {
    let citations = profile_citations(target);
    let (message, line, column) = parse_error_parts(error);
    let offset = byte_offset(source, line, column);
    let mut diagnostic = Diagnostic::error("grammar", REQUIREMENT_GRAMMAR, message)
        .with_citations(&citations)
        .with_context("line", line)
        .with_context("column", column)
        .with_context("rule", ())
        .with_context("expected", Vec::<String>::new())
        .with_context("engine", ENGINE);
    diagnostic = match offset {
        Some(offset) => diagnostic.with_context("offset", offset),
        None => diagnostic.with_context("offset", ()),
    };
    Report::new(
        Producer::new(PRODUCER_NAME, env!("CARGO_PKG_VERSION")),
        Profile::new(format!("{PROFILE_PREFIX}{target}"), citations),
        vec![diagnostic],
    )
}

fn parse_error_parts(error: &ParseError) -> (String, usize, usize) {
    let (line, column) = match error {
        ParseError::Lex(error) => error.source_position,
        ParseError::UnsupportedInlineData { line, column }
        | ParseError::Number { line, column, .. }
        | ParseError::UnexpectedClose { line, column, .. }
        | ParseError::Unterminated { line, column, .. } => (*line, *column),
    };
    (error.to_string(), line, column)
}

fn resolve_target(level: Option<u8>, header: Option<u8>) -> u8 {
    match level {
        Some(level) if (1..=3).contains(&level) => level,
        _ => header.unwrap_or(DEFAULT_LEVEL),
    }
}

fn profile_citations(level: u8) -> Vec<Citation> {
    vec![Citation::new(PLRM_URI).with_label(format!("PLRM 3rd ed.: LanguageLevel {level}"))]
}

fn entry_citation(keyword: &str, required_level: u8) -> Citation {
    if let Some(reason) = override_reason(keyword) {
        let uri = data_value("override_uri").unwrap_or_default();
        return Citation::new(uri).with_label(format!(
            "{reason}: {keyword}, LanguageLevel {required_level}"
        ));
    }
    let repository = data_value("guide_repository").unwrap_or_default();
    let commit = data_value("guide_commit").unwrap_or_default();
    let document = data_value("guide_document").unwrap_or_default();
    let slug = guide_slug(keyword);
    let uri = format!("https://github.com/{repository}/blob/{commit}/{document}/{slug}.adoc");
    Citation::new(uri).with_label(format!(
        "PostScript Language Guide: {keyword}, LanguageLevel {required_level}"
    ))
}

fn data_value(key: &str) -> Option<&'static str> {
    CITATIONS_DATA.lines().find_map(|line| {
        let rest = line.strip_prefix(key)?;
        rest.strip_prefix('\t')
    })
}

fn override_reason(keyword: &str) -> Option<&'static str> {
    CITATIONS_DATA.lines().find_map(|line| {
        let rest = line.strip_prefix("reason\t")?;
        let (name, reason) = rest.split_once('\t')?;
        (name == keyword).then_some(reason)
    })
}

fn guide_slug(keyword: &str) -> String {
    CITATIONS_DATA
        .lines()
        .find_map(|line| {
            let rest = line.strip_prefix("guide_slug\t")?;
            let (name, slug) = rest.split_once('\t')?;
            (name == keyword).then(|| slug.to_string())
        })
        .unwrap_or_else(|| keyword.to_string())
}

/// The byte offset of a one-based `(line, column)` in `source`, using the
/// crate lexer's line convention (LF advances the line and columns count
/// bytes).
fn byte_offset(source: &[u8], line: usize, column: usize) -> Option<usize> {
    if line == 0 || column == 0 {
        return None;
    }
    let line_start = if line == 1 {
        0
    } else {
        let mut current = 1usize;
        let mut start = None;
        for (index, byte) in source.iter().enumerate() {
            if *byte == b'\n' {
                current = current.saturating_add(1);
                if current == line {
                    start = Some(index.saturating_add(1));
                    break;
                }
            }
        }
        start?
    };
    Some(line_start.saturating_add(column.saturating_sub(1)))
}

/// The line that ends the DSC header, following the Ruby lens's boundary
/// rules: the first non-DSC token, `%%EndComments` at document scope,
/// `%%EOF`, or an inferred `%%Trailer`/`%%BeginDocument` boundary.
fn header_boundary_line(tokens: &[Token]) -> Option<usize> {
    let mut inferred: Option<usize> = None;
    let mut depth = 0usize;
    let mut boundary: Option<usize> = None;
    for token in tokens {
        if token.kind != TokenKind::Dsc {
            boundary = Some(token.line);
            break;
        }
        let Some(text) = dsc_text(token) else {
            boundary = Some(token.line);
            break;
        };
        if text == "EOF" {
            boundary = Some(token.line);
            break;
        }
        if text == "EndComments" && depth == 0 {
            return Some(token.line);
        }
        if text == "Trailer" {
            if inferred.is_none() {
                inferred = Some(token.line);
            }
        } else if text.starts_with("BeginDocument:") {
            if inferred.is_none() {
                inferred = Some(token.line);
            }
            depth = depth.saturating_add(1);
        } else if text == "EndDocument" {
            depth = depth.saturating_sub(1);
        }
    }
    match inferred {
        Some(line) => Some(line),
        None => boundary,
    }
}

fn dsc_text(token: &Token) -> Option<&str> {
    std::str::from_utf8(strip_bytes(&token.value)).ok()
}

/// The source's `%%LanguageLevel` DSC header value, when it is 1, 2 or 3
/// and appears before the header boundary.
fn header_language_level(tokens: &[Token]) -> Option<u8> {
    let end_line = header_boundary_line(tokens).unwrap_or(usize::MAX);
    let mut depth = 0usize;
    let mut level: Option<u8> = None;
    for token in tokens {
        match token.kind {
            TokenKind::ArrayOpen | TokenKind::ProcOpen | TokenKind::DictOpen => {
                depth = depth.saturating_add(1);
            }
            TokenKind::ArrayClose | TokenKind::ProcClose | TokenKind::DictClose => {
                depth = depth.saturating_sub(1);
            }
            TokenKind::Dsc if depth == 0 && token.line < end_line => {
                if let Some(parsed) = parse_language_level(&token.value) {
                    level = Some(parsed);
                }
            }
            _ => {}
        }
    }
    level.filter(|level| (1..=3).contains(level))
}

fn parse_language_level(value: &[u8]) -> Option<u8> {
    let text = strip_bytes(value);
    let rest = text.strip_prefix(LANGUAGE_LEVEL_PREFIX)?;
    let mut digits = rest;
    while let Some((&first, tail)) = digits.split_first() {
        if is_regex_whitespace(first) {
            digits = tail;
        } else {
            break;
        }
    }
    if digits.is_empty() || !digits.iter().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let mut number: u8 = 0;
    for digit in digits {
        number = number
            .saturating_mul(10)
            .saturating_add(digit.saturating_sub(b'0'));
        if number > 3 {
            return Some(4);
        }
    }
    Some(number)
}

fn is_regex_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 11 | 12 | b'\r')
}

fn is_strip_byte(byte: u8) -> bool {
    is_regex_whitespace(byte) || byte == 0
}

fn strip_bytes(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if !is_strip_byte(first) {
            break;
        }
        bytes = rest;
    }
    while let Some((&last, rest)) = bytes.split_last() {
        if !is_strip_byte(last) {
            break;
        }
        bytes = rest;
    }
    bytes
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Composite {
    Procedure,
    Array,
    Dictionary,
}

#[derive(Clone, PartialEq, Eq)]
enum Operand {
    Name(String),
    Procedure,
    Other,
}

struct Scope {
    composite: Option<Composite>,
    bindings: BTreeMap<String, bool>,
    stack: Vec<Operand>,
}

impl Scope {
    fn new(composite: Option<Composite>) -> Self {
        Self {
            composite,
            bindings: BTreeMap::new(),
            stack: Vec::new(),
        }
    }
}

struct LevelFinding {
    keyword: String,
    required: u8,
}

/// Walk the token stream in source order, collecting level findings and
/// unknown-name candidates. Names bound by `def` anywhere in the program are
/// exempt from unknown-name findings; calls to user procedures defined with
/// `def` in the same scope are not level-checked.
fn analyze(tokens: &[Token], target: u8) -> (Vec<LevelFinding>, Vec<String>) {
    let mut scopes = vec![Scope::new(None)];
    let mut level_findings: Vec<LevelFinding> = Vec::new();
    let mut unknown_names: Vec<String> = Vec::new();
    let mut unknown_seen: BTreeSet<String> = BTreeSet::new();
    let mut binding_names: BTreeSet<String> = BTreeSet::new();

    for token in tokens {
        match token.kind {
            TokenKind::Number | TokenKind::String | TokenKind::HexString => {
                if let Some(scope) = scopes.last_mut() {
                    scope.stack.push(Operand::Other);
                }
            }
            TokenKind::Name => {
                let name = String::from_utf8_lossy(&token.value).into_owned();
                if let Some(scope) = scopes.last_mut() {
                    scope.stack.push(Operand::Name(name));
                }
            }
            TokenKind::ArrayOpen => scopes.push(Scope::new(Some(Composite::Array))),
            TokenKind::ProcOpen => scopes.push(Scope::new(Some(Composite::Procedure))),
            TokenKind::DictOpen => scopes.push(Scope::new(Some(Composite::Dictionary))),
            TokenKind::ArrayClose | TokenKind::ProcClose | TokenKind::DictClose => {
                if scopes.len() > 1 {
                    if let Some(closed) = scopes.pop() {
                        let operand = match closed.composite {
                            Some(Composite::Procedure) => Operand::Procedure,
                            _ => Operand::Other,
                        };
                        if let Some(parent) = scopes.last_mut() {
                            parent.stack.push(operand);
                        }
                    }
                }
            }
            TokenKind::Operator => {
                let keyword = String::from_utf8_lossy(&token.value);
                let keyword = keyword.as_ref();
                let shadowed = scopes
                    .last()
                    .and_then(|scope| scope.bindings.get(keyword))
                    .copied()
                    .unwrap_or(false);
                if shadowed {
                    continue;
                }
                if keyword == "def" {
                    if let Some(scope) = scopes.last_mut() {
                        let value = scope.stack.pop().unwrap_or(Operand::Other);
                        if let Some(Operand::Name(name)) = scope.stack.pop() {
                            binding_names.insert(name.clone());
                            scope
                                .bindings
                                .insert(name, matches!(value, Operand::Procedure));
                        }
                    }
                    continue;
                }
                match vocabulary::level(keyword) {
                    Some(required) if required > target => {
                        level_findings.push(LevelFinding {
                            keyword: keyword.to_string(),
                            required,
                        });
                    }
                    None if unknown_seen.insert(keyword.to_string()) => {
                        unknown_names.push(keyword.to_string());
                    }
                    _ => {}
                }
                if let Some(scope) = scopes.last_mut() {
                    if let Some((pops, pushes)) = stack_effect(keyword) {
                        let keep = scope.stack.len().saturating_sub(pops);
                        scope.stack.truncate(keep);
                        for _ in 0..pushes {
                            scope.stack.push(Operand::Other);
                        }
                    }
                }
            }
            TokenKind::Dsc => {}
        }
    }

    let unknown_names = unknown_names
        .into_iter()
        .filter(|name| !binding_names.contains(name.as_str()))
        .collect();
    (level_findings, unknown_names)
}

/// Operand stack effects used only to recover the key and value of `def`
/// bindings. Operators missing from this table leave the stack untouched,
/// like the Ruby parser's unregistered operators.
fn stack_effect(keyword: &str) -> Option<(usize, usize)> {
    match keyword {
        "pop" => Some((1, 0)),
        "exch" => Some((2, 2)),
        "dup" => Some((1, 2)),
        "index" => Some((1, 1)),
        "roll" => Some((2, 0)),
        "count" => Some((0, 1)),
        "clear" => Some((0, 0)),
        "true" | "false" => Some((0, 1)),
        "add" | "sub" | "mul" | "div" | "idiv" | "mod" | "atan" | "exp" | "and" | "or" | "xor"
        | "eq" | "ne" | "gt" | "ge" | "lt" | "le" => Some((2, 1)),
        "neg" | "abs" | "ceiling" | "floor" | "round" | "truncate" | "sqrt" | "sin" | "cos"
        | "log" => Some((1, 1)),
        "moveto" | "lineto" | "rmoveto" | "rlineto" | "translate" | "scale" => Some((2, 0)),
        "curveto" | "rcurveto" => Some((6, 0)),
        "arc" | "arcn" => Some((5, 0)),
        "rotate" | "setgray" | "setlinewidth" | "setlinecap" | "setlinejoin" | "setmiterlimit"
        | "show" => Some((1, 0)),
        "findfont" | "scalefont" | "load" | "dict" | "array" | "string" | "length" => Some((1, 1)),
        "setfont" => Some((1, 0)),
        "setrgbcolor" => Some((3, 0)),
        "setcmykcolor" => Some((4, 0)),
        "setdash" => Some((2, 0)),
        "concat" => Some((1, 0)),
        "newpath" | "closepath" | "fill" | "stroke" | "eofill" | "clip" | "eoclip" | "gsave"
        | "grestore" | "showpage" | "end" => Some((0, 0)),
        "save" => Some((0, 1)),
        "restore" | "begin" | "loop" | "exec" => Some((1, 0)),
        "if" | "repeat" | "store" | "put" => Some((2, 0)),
        "ifelse" => Some((3, 0)),
        "for" => Some((4, 0)),
        "known" | "get" => Some((2, 1)),
        _ => None,
    }
}
