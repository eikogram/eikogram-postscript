//! The DSC document header, matching Ruby's `AstBuilder` at document scope.

use crate::{Token, TokenKind};
use std::collections::BTreeSet;

/// The document header built from top-level DSC tokens.
///
/// Text retains its original bytes. Unsigned integers use canonical decimal
/// strings because the Ruby header accepts integers of arbitrary size.
///
/// Fields may be added in a minor release; start from [`Header::default`]
/// to build one by hand.
#[derive(Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Header {
    /// `%%BoundingBox:` as `[llx, lly, urx, ury]`.
    pub bounding_box: Option<[f64; 4]>,
    /// `%%HiResBoundingBox:` as `[llx, lly, urx, ury]`.
    pub hires_bounding_box: Option<[f64; 4]>,
    /// `%%Title:` text.
    pub title: Option<Vec<u8>>,
    /// `%%Creator:` text.
    pub creator: Option<Vec<u8>>,
    /// `%%CreationDate:` text.
    pub creation_date: Option<Vec<u8>>,
    /// First value of `%%Pages:`.
    pub page_count: Option<String>,
    /// Second value of `%%Pages:`.
    pub pages: Option<String>,
    /// `%%LanguageLevel:` value.
    pub language_level: Option<String>,
    /// Whether the document is EPSF; the reader currently leaves it false,
    /// as the Ruby header does.
    pub epsf: bool,
    /// Unrecognized DSC lines. Each entry maps to true in the Ruby header.
    pub custom: BTreeSet<Vec<u8>>,
}

/// How many DSC lines [`Header::from_tokens`] saw and applied.
///
/// Fields may be added in a minor release.
#[derive(Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct DscCounts {
    /// Every DSC line in the token stream, at any depth.
    pub seen: usize,
    /// Top-level DSC lines passed to the header parser, including markers.
    pub applied: usize,
}

impl Header {
    /// The EPS container header comments for this parsed DSC header, without rescanning
    /// the source. See [`crate::eps::Comments::from_header`] for the fields carried over.
    pub fn eps_comments(&self) -> crate::eps::Comments {
        crate::eps::Comments::from_header(self)
    }

    /// Extract the document header from the full lexer token stream.
    pub fn from_tokens(tokens: &[Token]) -> (Self, DscCounts) {
        let mut header = Self::default();
        let mut counts = DscCounts::default();
        let mut depth = 0usize;
        for token in tokens {
            match token.kind {
                TokenKind::ArrayOpen | TokenKind::ProcOpen | TokenKind::DictOpen => {
                    depth = depth.saturating_add(1)
                }
                TokenKind::ArrayClose | TokenKind::ProcClose | TokenKind::DictClose => {
                    depth = depth.saturating_sub(1);
                }
                TokenKind::Dsc => {
                    counts.seen = counts.seen.saturating_add(1);
                    if depth == 0 {
                        counts.applied = counts.applied.saturating_add(1);
                        header.apply(&token.value);
                    }
                }
                _ => {}
            }
        }
        (header, counts)
    }

    fn apply(&mut self, text: &[u8]) {
        let text = trim(text, |byte| byte == 0 || whitespace(byte));
        if text.starts_with(b"EOF") || text.starts_with(b"EndComments") {
            return;
        }
        let mut parts = text.splitn(2, |&byte| byte == b':');
        if let (Some(key), Some(value)) = (parts.next(), parts.next()) {
            let value = trim(value, whitespace);
            let recognized = match key {
                b"BoundingBox" => assign(&mut self.bounding_box, bounding_box(value)),
                b"HiResBoundingBox" => assign(&mut self.hires_bounding_box, bounding_box(value)),
                b"Title" => assign(&mut self.title, text_value(value)),
                b"Creator" => assign(&mut self.creator, text_value(value)),
                b"CreationDate" => assign(&mut self.creation_date, text_value(value)),
                b"LanguageLevel" => assign(&mut self.language_level, decimal(value)),
                b"Pages" => {
                    if let [Some(count), Some(pages)] =
                        fields(value).map(decimal).collect::<Vec<_>>().as_slice()
                    {
                        self.page_count = Some(count.clone());
                        self.pages = Some(pages.clone());
                        true
                    } else {
                        false
                    }
                }
                _ => false,
            };
            if recognized {
                return;
            }
        }
        self.custom.insert(text.to_vec());
    }
}

fn assign<T>(slot: &mut Option<T>, value: Option<T>) -> bool {
    if let Some(value) = value {
        *slot = Some(value);
        true
    } else {
        false
    }
}

fn whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 11 | 12)
}

fn trim(mut bytes: &[u8], predicate: impl Fn(u8) -> bool) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if !predicate(first) {
            break;
        }
        bytes = rest;
    }
    while let Some((&last, rest)) = bytes.split_last() {
        if !predicate(last) {
            break;
        }
        bytes = rest;
    }
    bytes
}

fn fields(value: &[u8]) -> impl Iterator<Item = &[u8]> {
    value
        .split(|&byte| whitespace(byte))
        .filter(|word| !word.is_empty())
}

fn text_value(value: &[u8]) -> Option<Vec<u8>> {
    (!value.is_empty() && !value.contains(&b'\n')).then(|| value.to_vec())
}

fn decimal(value: &[u8]) -> Option<String> {
    if value.is_empty() || !value.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let digits = std::str::from_utf8(value).ok()?.trim_start_matches('0');
    Some(if digits.is_empty() { "0" } else { digits }.into())
}

fn bounding_box(value: &[u8]) -> Option<[f64; 4]> {
    let mut words = fields(value);
    let mut coordinates = [0.0; 4];
    for coordinate in &mut coordinates {
        let word = words.next()?;
        if !word
            .iter()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'))
        {
            return None;
        }
        *coordinate = ruby_float(word);
    }
    words.next().is_none().then_some(coordinates)
}

// String#to_f reads the decimal prefix and ignores an incomplete exponent.
fn ruby_float(word: &[u8]) -> f64 {
    let sign = usize::from(matches!(word.first(), Some(b'+' | b'-')));
    let mut end = sign;
    let digits = |start| {
        word.get(start..)
            .unwrap_or_default()
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
    };
    end = end.saturating_add(digits(end));
    let integral = end.saturating_sub(sign);
    let fractional = if word.get(end) == Some(&b'.') {
        let count = digits(end.saturating_add(1));
        end = end.saturating_add(1).saturating_add(count);
        count
    } else {
        0
    };
    if integral == 0 && fractional == 0 {
        return 0.0;
    }
    if matches!(word.get(end), Some(b'e' | b'E')) {
        let exponent = end.saturating_add(1);
        let start =
            exponent.saturating_add(usize::from(matches!(word.get(exponent), Some(b'+' | b'-'))));
        let count = digits(start);
        if count != 0 {
            end = start.saturating_add(count);
        }
    }
    word.get(..end)
        .and_then(|prefix| std::str::from_utf8(prefix).ok())
        .and_then(|prefix| prefix.parse().ok())
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extract(source: &str) -> (Header, DscCounts) {
        Header::from_tokens(&crate::tokenize(source).unwrap())
    }

    #[test]
    fn reads_every_ruby_key_and_retains_unrecognized_lines() {
        let (header, counts) = extract(concat!(
            "%% BoundingBox: -2 +3 .5 6e1 \n",
            "%%HiResBoundingBox: 1.25 -1e-2 4.e1 7+2\n",
            "%%Title: older\n%%Title: (New: title)\n%%Title:\n",
            "%%Creator: Someone\n%%CreationDate: Today\n",
            "%%Pages: 003 01\n%%Pages: 12\n",
            "%%LanguageLevel: 18446744073709551616\n",
            "%%EndComments suffix\n%%EOF suffix\n",
        ));
        assert_eq!(header.bounding_box, Some([-2., 3., 0.5, 60.]));
        assert_eq!(header.hires_bounding_box, Some([1.25, -0.01, 40., 7.]));
        assert_eq!(header.title.as_deref(), Some(b"(New: title)".as_slice()));
        assert_eq!(header.creator.as_deref(), Some(b"Someone".as_slice()));
        assert_eq!(header.creation_date.as_deref(), Some(b"Today".as_slice()));
        assert_eq!(header.page_count.as_deref(), Some("3"));
        assert_eq!(header.pages.as_deref(), Some("1"));
        assert_eq!(
            header.language_level.as_deref(),
            Some("18446744073709551616")
        );
        assert!(!header.epsf);
        assert_eq!(
            header.custom,
            BTreeSet::from([b"Pages: 12".to_vec(), b"Title:".to_vec()])
        );
        assert_eq!(
            counts,
            DscCounts {
                seen: 12,
                applied: 12
            }
        );
    }

    #[test]
    fn nested_dsc_is_seen_but_not_applied() {
        let (header, counts) = extract(concat!(
            "%%Title: document\n",
            "{\n%%Title: procedure\n[\n%%Title: array\n]\n}\n",
            "<<\n%%Title: dictionary\n>>\n",
            "%%LanguageLevel: 2\n",
        ));
        assert_eq!(header.title.as_deref(), Some(b"document".as_slice()));
        assert_eq!(header.language_level.as_deref(), Some("2"));
        assert_eq!(
            counts,
            DscCounts {
                seen: 5,
                applied: 2
            }
        );
    }
}
