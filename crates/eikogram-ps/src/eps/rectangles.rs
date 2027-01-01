//! A bounded subset of PostScript used for simple EPS previews.
//!
//! Ported from craft-libs `crates/eps` (craft-eps), commit
//! `f8b339fc4a1ce9ad96d4361479ec1b517476a1c5`.
//! Copyright (c) 2026 ArtCraft Team and the craft-libs contributors.
//! Licensed under MIT OR Apache-2.0; see `NOTICE` in this crate.

use std::collections::HashMap;

/// A solid rectangle drawn by a simple EPS program.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rectangle {
    /// Left edge in PostScript points.
    pub x: f64,
    /// Bottom edge in PostScript points.
    pub y: f64,
    /// Width in PostScript points.
    pub width: f64,
    /// Height in PostScript points.
    pub height: f64,
    /// Straight sRGB RGBA.
    pub color: [u8; 4],
}

/// Most rectangles [`simple_rectangles`] returns before giving up.
pub const MAX_SIMPLE_RECTANGLES: usize = 200_000;
/// Most tokens [`simple_rectangles`] reads before giving up.
pub const MAX_SIMPLE_RECTANGLE_TOKENS: usize = 2_000_000;
/// Most nested `gsave`s [`simple_rectangles`] remembers before giving up.
pub const MAX_SIMPLE_RECTANGLE_SAVE_DEPTH: usize = 64;

/// Simple PostScript tokens without comments, with braces kept as individual tokens.
fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(['\n', '\r']).flat_map(|line| {
        line.split('%')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .flat_map(|word| word.split_inclusive(['{', '}']))
            .flat_map(|piece| {
                let (body, brace) = match piece.char_indices().last() {
                    Some((at, '{' | '}')) => (piece.get(..at).unwrap_or(""), piece.get(at..)),
                    _ => (piece, None),
                };
                [Some(body).filter(|body| !body.is_empty()), brace]
                    .into_iter()
                    .flatten()
            })
    })
}

/// Remove the top `N` values from `stack` in bottom-to-top order.
fn pop_numbers<const N: usize>(stack: &mut Vec<f64>) -> Option<[f64; N]> {
    if stack.len() < N {
        return None;
    }
    let mut values = [0.0; N];
    for slot in values.iter_mut().rev() {
        *slot = stack.pop()?;
    }
    Some(values)
}

/// Read solid rectangle fills and their sRGB colours from the restricted PostScript subset used
/// by simple EPS previews. None means the program uses an unsupported operator or exceeds a
/// fixed work bound. The function never executes PostScript.
pub fn simple_rectangles(ps: &[u8]) -> Option<Vec<Rectangle>> {
    let text = std::str::from_utf8(ps).ok()?;
    let mut aliases: HashMap<String, String> = HashMap::new();
    let mut stack: Vec<f64> = Vec::new();
    let mut color = [0u8, 0, 0, 255];
    let mut saved: Vec<[u8; 4]> = Vec::new();
    let mut rectangles = Vec::new();
    let mut input = tokens(text);
    let mut count = 0usize;
    while let Some(token) = input.next() {
        count = count.saturating_add(1);
        if count > MAX_SIMPLE_RECTANGLE_TOKENS {
            return None;
        }
        if let Ok(value) = token.parse::<f64>() {
            if !value.is_finite() {
                return None;
            }
            stack.push(value);
            continue;
        }
        if let Some(name) = token.strip_prefix('/') {
            let mut body: Vec<&str> = Vec::new();
            while body.len() < 5 {
                count = count.saturating_add(1);
                if count > MAX_SIMPLE_RECTANGLE_TOKENS {
                    return None;
                }
                match input.next() {
                    Some("def") | None => break,
                    Some(token) => body.push(token),
                }
            }
            let op = match body.as_slice() {
                ["{", op, "}"] | ["{", op, "}", _] => (*op).to_string(),
                _ => return None,
            };
            aliases.insert(name.to_string(), op);
            continue;
        }
        let op = aliases.get(token).map_or(token, String::as_str);
        match op {
            "setcmykcolor" => {
                let [c, m, y, k] = pop_numbers::<4>(&mut stack)?;
                let black = k.clamp(0.0, 1.0);
                let channel = |value: f64| {
                    ((1.0 - value.clamp(0.0, 1.0)) * (1.0 - black) * 255.0).round() as u8
                };
                color = [channel(c), channel(m), channel(y), 255];
            }
            "setrgbcolor" => {
                let [r, g, b] = pop_numbers::<3>(&mut stack)?;
                let channel = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
                color = [channel(r), channel(g), channel(b), 255];
            }
            "setgray" => {
                let [g] = pop_numbers::<1>(&mut stack)?;
                let gray = (g.clamp(0.0, 1.0) * 255.0).round() as u8;
                color = [gray, gray, gray, 255];
            }
            "rectfill" => {
                let [x, y, width, height] = pop_numbers::<4>(&mut stack)?;
                if rectangles.len() >= MAX_SIMPLE_RECTANGLES {
                    return None;
                }
                let x1 = x + width;
                let y1 = y + height;
                if !x1.is_finite() || !y1.is_finite() {
                    return None;
                }
                rectangles.push(Rectangle {
                    x: x.min(x1),
                    y: y.min(y1),
                    width: (x1 - x).abs(),
                    height: (y1 - y).abs(),
                    color,
                });
            }
            "gsave" | "save" => {
                if saved.len() >= MAX_SIMPLE_RECTANGLE_SAVE_DEPTH {
                    return None;
                }
                saved.push(color);
            }
            "grestore" | "restore" => {
                if let Some(previous) = saved.pop() {
                    color = previous;
                }
            }
            "pop" => {
                pop_numbers::<1>(&mut stack)?;
            }
            "bind" | "newpath" | "showpage" | "end" | "begin" => {}
            _ => return None,
        }
    }
    (!rectangles.is_empty()).then_some(rectangles)
}
