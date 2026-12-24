//! Checks the "Coverage parity" table in the README against the corpus.
//!
//! Token and DSC counters are `fixtures - allowlisted divergences`: the
//! `parity` and `dsc_parity` tests already fail on any unlisted mismatch and
//! on any stale allowlist entry, so the allowlists are exact. Operator and
//! serializer counters are recomputed here.

use eikogram_postscript_core::{
    serialize::{emit_hex, emit_name, emit_string, format_integer, format_number},
    vocabulary,
};
use std::{fs, path::Path};

const README: &str = include_str!("../../../README.adoc");
const QUALIFICATION: &str = include_str!("../../../QUALIFICATION.adoc");

fn fixtures() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn count_inputs(directory: &Path) -> usize {
    let mut count = 0;
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            count += count_inputs(&path);
        } else if matches!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("ps" | "eps")
        ) {
            count += 1;
        }
    }
    count
}

fn allowlist(name: &str) -> Vec<(String, String)> {
    fs::read_to_string(fixtures().join(name))
        .unwrap()
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let (path, reason) = line.split_once('\t').expect("path TAB reason");
            (path.to_owned(), reason.to_owned())
        })
        .collect()
}

fn corpus_size() -> usize {
    ["focused", "upstream"]
        .iter()
        .map(|directory| count_inputs(&fixtures().join(directory)))
        .sum()
}

fn operators() -> (usize, usize) {
    let data = include_str!("../../../data/operators.json");
    let (mut covered, mut total) = (0, 0);
    for row in data.lines().filter(|row| row.starts_with("  \"")) {
        let fields: Vec<_> = row.split('"').collect();
        let level: u8 = fields[2]
            .trim_start_matches(": ")
            .trim_end_matches(',')
            .parse()
            .unwrap();
        total += 1;
        if vocabulary::level(fields[1]) == Some(level) {
            covered += 1;
        }
    }
    (covered, total)
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

fn serializer_vectors() -> (usize, usize) {
    let text = include_str!("fixtures/serialize.json");
    let (mut matched, mut total) = (0, 0);
    for row in text.lines().filter(|line| line.trim().starts_with("[\"")) {
        let row = row.trim().trim_end_matches(',');
        let inner = row
            .strip_prefix("[\"")
            .unwrap()
            .strip_suffix("\"]")
            .unwrap();
        let fields: Vec<_> = inner.split("\",\"").collect();
        let [kind, input, expected] = fields[..] else {
            panic!("invalid vector: {row}");
        };
        let (actual, expected) = match kind {
            "float" => (
                format_number(input.parse().unwrap()).unwrap().into_bytes(),
                expected.as_bytes().to_vec(),
            ),
            "float_error" => (
                format_number(input.parse().unwrap())
                    .unwrap_err()
                    .to_string()
                    .into_bytes(),
                expected.as_bytes().to_vec(),
            ),
            "integer" => (
                format_integer(input.parse().unwrap()).into_bytes(),
                expected.as_bytes().to_vec(),
            ),
            "string" => (emit_string(&unhex(input)), unhex(expected)),
            "hex" => (emit_hex(&unhex(input)), unhex(expected)),
            "name" | "literal_name" => (
                emit_name(&unhex(input), kind == "literal_name"),
                unhex(expected),
            ),
            _ => panic!("unknown vector kind: {kind}"),
        };
        total += 1;
        if actual == expected {
            matched += 1;
        }
    }
    (matched, total)
}

/// The README cell after `| <label> | `, up to the next ` |` or end of line.
fn readme_cell(label: &str) -> &'static str {
    let prefix = format!("| {label} | ");
    let line = README
        .lines()
        .find(|line| line.starts_with(&prefix))
        .unwrap_or_else(|| panic!("README Coverage parity table has no row `{label}`"));
    line[prefix.len()..].split(" |").next().unwrap().trim()
}

fn assert_counter(label: &str, matched: usize, total: usize) {
    assert_eq!(
        readme_cell(label),
        format!("{matched}/{total}"),
        "README Coverage parity row `{label}` is out of date"
    );
}

#[test]
fn readme_has_a_coverage_parity_section() {
    assert!(
        README.lines().any(|line| line == "=== Coverage parity"),
        "README must have a `=== Coverage parity` section"
    );
}

#[test]
fn readme_coverage_table_matches_the_counters() {
    let total = corpus_size();
    assert!(total > 0);
    assert_counter(
        "Token streams",
        total - allowlist("allowlist.tsv").len(),
        total,
    );
    assert_counter(
        "DSC headers",
        total - allowlist("dsc_allowlist.tsv").len(),
        total,
    );
    let (covered, operators) = operators();
    assert_counter("Operators", covered, operators);
    let (matched, vectors) = serializer_vectors();
    assert_counter("Serializer vectors", matched, vectors);
}

#[test]
fn qualification_operator_coverage_matches_the_counter() {
    let prefix = "| operator coverage: ";
    let value = QUALIFICATION
        .lines()
        .find_map(|line| line.strip_prefix(prefix))
        .unwrap_or_else(|| panic!("QUALIFICATION.adoc has no `{prefix}` row"));
    let (covered, operators) = operators();
    assert_eq!(
        value.trim(),
        format!("{covered}/{operators}"),
        "QUALIFICATION.adoc operator coverage is out of date"
    );
}

#[test]
fn readme_lists_every_allowlisted_divergence_with_its_reason() {
    for (file, kind) in [("allowlist.tsv", "Token"), ("dsc_allowlist.tsv", "DSC")] {
        for (path, reason) in allowlist(file) {
            let prefix = format!("| {kind} divergence: `{path}` | ");
            assert!(
                README
                    .lines()
                    .any(|line| line.starts_with(&prefix) && line.contains(&reason)),
                "README Coverage parity table must list `{path}` with its reason: {reason}"
            );
        }
    }
}

#[test]
fn readme_lists_no_divergence_that_is_not_allowlisted() {
    let listed: Vec<String> = ["allowlist.tsv", "dsc_allowlist.tsv"]
        .iter()
        .flat_map(|file| allowlist(file))
        .map(|(path, _)| format!("`{path}`"))
        .collect();
    for line in README
        .lines()
        .filter(|line| line.contains(" divergence: `"))
    {
        assert!(
            listed.iter().any(|path| line.contains(path)),
            "README lists a divergence that is not allowlisted: {line}"
        );
    }
}
