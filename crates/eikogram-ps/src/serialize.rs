//! Ruby-compatible literal emitters and a source spelling preserving token writer.

use crate::{tokenize, Token, TokenKind};
use std::{fmt::Write, string::FromUtf8Error};

/// [`format_number`] was given NaN or an infinity, which PostScript cannot
/// spell. The message names the value as `NaN`, `Infinity` or `-Infinity`.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("non-finite number: {0}")]
#[non_exhaustive]
pub struct NonFiniteNumber(&'static str);

/// Format a floating point number as Ruby's Postscript::FormatNumber does.
pub fn format_number(value: f64) -> Result<String, NonFiniteNumber> {
    if !value.is_finite() {
        return Err(NonFiniteNumber(if value.is_nan() {
            "NaN"
        } else if value.is_sign_negative() {
            "-Infinity"
        } else {
            "Infinity"
        }));
    }
    if value == 0.0 {
        return Ok("0".into());
    }
    if value.fract() == 0.0 {
        return Ok(format!("{value:.0}"));
    }
    let fixed = ruby_near_half(value).unwrap_or_else(|| format!("{value:.4}"));
    Ok(fixed.trim_end_matches('0').trim_end_matches('.').into())
}

// Ruby 3.4's dtoa mode 3 treats values in its floating-point error
// window around a midpoint as ties. Rust rounds the exact binary
// value, so the two can disagree inside that window.
fn ruby_near_half(value: f64) -> Option<String> {
    let magnitude = value.abs();
    if !(0.0001..1e10).contains(&magnitude) {
        return None;
    }
    let bits = magnitude.to_bits();
    let binary_exponent = (bits >> 52) as i32;
    let binary_exponent = binary_exponent.saturating_sub(1023);
    let mantissa = f64::from_bits((bits & 0x000f_ffff_ffff_ffff) | (1023 << 52));
    // Use Ruby's decimal exponent estimate before scaling. Its correction
    // below 1 increases the error window by one operation.
    let mut exponent = ((mantissa - 1.5) * 0.289_529_654_602_168
        + 0.176_091_259_055_8
        + f64::from(binary_exponent) * std::f64::consts::LOG10_2)
        .floor() as i32;
    if exponent >= 0 && magnitude < 10_f64.powi(exponent) {
        exponent = exponent.saturating_sub(1);
    }
    let mut digits = exponent.saturating_add(5);
    let scale = 10_f64.powi(exponent.saturating_abs());
    let mut digit = if exponent >= 0 {
        magnitude / scale
    } else {
        magnitude * scale
    };
    let mut operations = 2.0;
    if exponent < 0 && digit < 1.0 {
        digits = digits.saturating_sub(1);
        digit *= 10.0;
        operations += 1.0;
    }
    if !(1..=14).contains(&digits) {
        return None;
    }
    let epsilon = (operations * digit + 7.0) * f64::EPSILON * 10_f64.powi(digits.saturating_sub(1));
    let mut units = 0_u64;
    for index in 0..digits {
        let integer = digit as u64;
        units = units.saturating_mul(10).saturating_add(integer);
        digit -= integer as f64;
        if index.saturating_add(1) < digits {
            digit *= 10.0;
        }
    }
    if (0.5 - epsilon..=0.5 + epsilon).contains(&digit) {
        units = units.saturating_add(units % 2);
        let sign = if value.is_sign_negative() { "-" } else { "" };
        Some(format!("{sign}{}.{:04}", units / 10_000, units % 10_000))
    } else {
        None
    }
}

/// Emit an integer without converting it to a floating point number.
pub fn format_integer(value: i128) -> String {
    value.to_string()
}

/// Emit a parenthesized string using Ruby's escapes. The output may contain
/// non-UTF-8 bytes.
pub fn emit_string(value: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(value.len().saturating_add(2));
    output.push(b'(');
    for &byte in value {
        match byte {
            b'(' | b')' | b'\\' => output.extend_from_slice(&[b'\\', byte]),
            b'\n' => output.extend_from_slice(br"\n"),
            b'\r' => output.extend_from_slice(br"\r"),
            b'\t' => output.extend_from_slice(br"\t"),
            _ => output.push(byte),
        }
    }
    output.push(b')');
    output
}

/// Wrap the supplied hex digits, preserving their case.
pub fn emit_hex(value: &[u8]) -> Vec<u8> {
    [b"<", value, b">"].concat()
}

/// Emit a name, with a slash if literal.
pub fn emit_name(value: &[u8], literal: bool) -> Vec<u8> {
    if literal {
        [b"/", value].concat()
    } else {
        value.to_vec()
    }
}

/// Recover source spellings for tokens produced by tokenizing this source.
/// The token model stores the start position and decoded value, so the
/// string and hex closing delimiters must be located in the source.
pub fn source_spellings<'a>(tokens: &[Token], source: &'a str) -> Vec<Option<&'a str>> {
    let line_starts: Vec<_> = std::iter::once(0)
        .chain(
            source
                .match_indices('\n')
                .map(|(offset, _)| offset.saturating_add(1)),
        )
        .collect();
    tokens
        .iter()
        .map(|token| {
            let line_start = *line_starts.get(token.line.checked_sub(1)?)?;
            let start = line_start.checked_add(token.column.checked_sub(1)?)?;
            let start = if token.kind == TokenKind::Dsc {
                start.checked_sub(2)?
            } else {
                start
            };
            let tail = source.get(start..)?;
            let length = match token.kind {
                TokenKind::String => string_length(tail.as_bytes())?,
                TokenKind::HexString => tail.find('>')?.checked_add(1)?,
                TokenKind::Dsc => tail.find('\n').unwrap_or(tail.len()),
                TokenKind::Name => token.value.len().checked_add(usize::from(token.literal))?,
                _ => token.value.len(),
            };
            tail.get(..length)
        })
        .collect()
}

fn string_length(bytes: &[u8]) -> Option<usize> {
    let mut body = bytes.strip_prefix(b"(")?.iter().enumerate();
    let mut depth = 1_usize;
    while let Some((offset, byte)) = body.next() {
        match byte {
            b'\\' => {
                body.next();
            }
            b'(' => depth = depth.saturating_add(1),
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return offset.checked_add(2);
                }
            }
            _ => {}
        }
    }
    None
}

/// Write tokens as UTF-8 PostScript with one token per line. Pass the source
/// that produced the tokens to preserve their original spellings. With no
/// source, the writer uses token values and octal escapes for string bytes
/// outside printable ASCII. Hand-built non-string values must be valid UTF-8.
pub fn serialize(tokens: &[Token], source: Option<&str>) -> Result<String, FromUtf8Error> {
    let spellings = source.map(|source| source_spellings(tokens, source));
    let mut output = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let spelling = spellings
            .as_ref()
            .and_then(|spellings| spellings.get(index).copied().flatten());
        match (token.kind, spelling) {
            (TokenKind::String, Some(text)) if string_matches(text, token) => {
                output.extend_from_slice(text.as_bytes());
            }
            (TokenKind::String, _) => {
                output.extend_from_slice(octal_string(&token.value).as_bytes())
            }
            (_, Some(text)) => output.extend_from_slice(text.as_bytes()),
            (TokenKind::Name, None) => {
                output.extend_from_slice(&emit_name(&token.value, token.literal));
            }
            (TokenKind::HexString, None) => output.extend_from_slice(&emit_hex(&token.value)),
            (TokenKind::Dsc, None) => {
                output.extend_from_slice(b"%%");
                output.extend_from_slice(&token.value);
            }
            (_, None) => output.extend_from_slice(&token.value),
        }
        output.push(b'\n');
    }
    String::from_utf8(output)
}

fn string_matches(text: &str, token: &Token) -> bool {
    tokenize(text).is_ok_and(|tokens| match tokens.as_slice() {
        [parsed] => {
            parsed.kind == token.kind
                && parsed.value == token.value
                && parsed.literal == token.literal
        }
        _ => false,
    })
}

fn octal_string(value: &[u8]) -> String {
    let mut output = String::from("(");
    for &byte in value {
        match byte {
            b'(' | b')' | b'\\' => {
                output.push('\\');
                output.push(char::from(byte));
            }
            b' '..=b'~' => output.push(char::from(byte)),
            _ => {
                // String's fmt::Write implementation always returns Ok.
                let _ = write!(output, "\\{byte:03o}");
            }
        }
    }
    output.push(')');
    output
}
