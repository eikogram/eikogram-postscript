use eikogram_postscript_core::{tokenize, TokenKind};
use std::{collections::BTreeMap, fs, path::Path};

fn json_string(value: &str) -> String {
    let mut result = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            '\u{8}' => result.push_str("\\b"),
            '\u{c}' => result.push_str("\\f"),
            ch if ch < ' ' => result.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => result.push(ch),
        }
    }
    result.push('"');
    result
}

// Match the generator's canonical JSON without requiring Ruby or a JSON crate.
fn snapshot(source: &str) -> String {
    match tokenize(source) {
        Ok(tokens) => {
            let records: Vec<_> = tokens.iter().map(|token| {
                let kind = match token.kind {
                    TokenKind::Number => "number",
                    TokenKind::Operator => "operator",
                    TokenKind::Name => "name",
                    TokenKind::ArrayOpen => "array_open",
                    TokenKind::ArrayClose => "array_close",
                    TokenKind::ProcOpen => "proc_open",
                    TokenKind::ProcClose => "proc_close",
                    TokenKind::DictOpen => "dict_open",
                    TokenKind::DictClose => "dict_close",
                    TokenKind::String => "string",
                    TokenKind::HexString => "hexstring",
                    TokenKind::Dsc => "dsc",
                    // No Ruby golden names a newer kind, so the snapshot differs.
                    _ => "unknown",
                };
                let bytes: Vec<_> = token.value.iter().map(u8::to_string).collect();
                format!("{{\"type\":\"{kind}\",\"value\":[{}],\"line\":{},\"column\":{},\"literal\":{}}}",
                    bytes.join(","), token.line, token.column, token.literal)
            }).collect();
            format!("{{\"tokens\":[{}]}}\n", records.join(","))
        }
        Err(error) => format!(
            "{{\"error\":{{\"message\":{},\"line\":{},\"column\":{}}}}}\n",
            json_string(&error.message),
            error.source_position.0,
            error.source_position.1
        ),
    }
}

fn collect(
    root: &Path,
    directory: &Path,
    inputs: &mut BTreeMap<String, String>,
    goldens: &mut BTreeMap<String, String>,
) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(root, &path, inputs, goldens);
            continue;
        }
        let name = path
            .strip_prefix(root)
            .unwrap()
            .to_str()
            .unwrap()
            .replace('\\', "/");
        match path.extension().and_then(|ext| ext.to_str()) {
            Some("ps" | "eps") => {
                inputs.insert(
                    name,
                    fs::read_to_string(path).expect("UTF-8 source fixture"),
                );
            }
            Some("json") => {
                goldens.insert(
                    name.strip_suffix(".json").unwrap().to_owned(),
                    fs::read_to_string(path).unwrap(),
                );
            }
            _ => panic!("unexpected fixture: {name}"),
        }
    }
}

fn allowlist(text: &str) -> BTreeMap<String, String> {
    let mut entries = BTreeMap::new();
    for line in text
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let (path, reason) = line
            .split_once('\t')
            .expect("allowlist requires path TAB reason");
        assert!(
            !reason.trim().is_empty(),
            "allowlist reason missing: {path}"
        );
        assert!(
            entries.insert(path.to_owned(), reason.to_owned()).is_none(),
            "duplicate allowlist entry: {path}"
        );
    }
    entries
}

#[test]
fn ruby_token_parity() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut inputs = BTreeMap::new();
    let mut goldens = BTreeMap::new();
    for directory in ["focused", "upstream"] {
        collect(&root, &root.join(directory), &mut inputs, &mut goldens);
    }
    assert!(!inputs.is_empty(), "empty parity corpus");
    assert_eq!(
        inputs.keys().collect::<Vec<_>>(),
        goldens.keys().collect::<Vec<_>>(),
        "missing or orphan golden; regenerate with scripts/ruby_tokens.rb"
    );
    let mut allowed = allowlist(&fs::read_to_string(root.join("allowlist.tsv")).unwrap());
    let mut matched = 0;
    let mut failures = Vec::new();
    for (name, source) in &inputs {
        let actual = snapshot(source);
        let expected = &goldens[name];
        let reason = allowed.remove(name);
        if &actual == expected {
            matched += 1;
            if reason.is_some() {
                failures.push(format!("{name}: stale allowlist entry; parity now matches"));
            }
        } else if let Some(reason) = reason {
            eprintln!("known divergence: {name}: {reason}");
        } else {
            let offset = actual
                .bytes()
                .zip(expected.bytes())
                .position(|(a, b)| a != b)
                .unwrap_or(actual.len().min(expected.len()));
            failures.push(format!("{name}: unlisted mismatch at JSON byte {offset}"));
        }
    }
    for name in allowed.keys() {
        failures.push(format!("{name}: allowlisted fixture does not exist"));
    }
    // Bypass libtest's capture so the required command always reports coverage.
    use std::io::Write;
    writeln!(
        std::io::stdout(),
        "token parity: {matched}/{}",
        inputs.len()
    )
    .unwrap();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn snapshot_preserves_binary_values_and_error_text() {
    assert_eq!(snapshot(r"(\000\377)"), "{\"tokens\":[{\"type\":\"string\",\"value\":[0,255],\"line\":1,\"column\":1,\"literal\":false}]}\n");
    assert_eq!(snapshot("<\">"), "{\"error\":{\"message\":\"invalid hex digit \\\"\\\\\\\"\\\" in a hex string\",\"line\":1,\"column\":2}}\n");
}

#[test]
#[should_panic(expected = "allowlist reason missing")]
fn allowlist_requires_a_reason() {
    allowlist("focused/example.ps\t ");
}

#[test]
#[should_panic(expected = "duplicate allowlist entry")]
fn allowlist_rejects_duplicates() {
    allowlist("a.ps\treason\na.ps\treason");
}

#[path = "dsc_parity.rs"]
mod dsc_parity;
