use eikogram_postscript_core::{dsc::Header, tokenize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

fn byte_array(bytes: &[u8]) -> String {
    let values: Vec<_> = bytes.iter().map(u8::to_string).collect();
    format!("[{}]", values.join(","))
}

fn optional<T>(value: Option<T>, encode: impl FnOnce(T) -> String) -> String {
    value.map_or_else(|| "null".into(), encode)
}

fn coordinates(value: [f64; 4]) -> String {
    let values = value.map(|coordinate| format!("\"{:016x}\"", coordinate.to_bits()));
    format!("[{}]", values.join(","))
}

fn snapshot(header: &Header) -> String {
    let custom: Vec<_> = header
        .custom
        .iter()
        .map(|entry| byte_array(entry))
        .collect();
    format!(
        concat!(
            "{{\"bounding_box\":{},\"hires_bounding_box\":{},",
            "\"title\":{},\"creator\":{},\"creation_date\":{},",
            "\"pages\":{},\"page_count\":{},\"epsf\":{},",
            "\"language_level\":{},\"custom\":[{}]}}"
        ),
        optional(header.bounding_box, coordinates),
        optional(header.hires_bounding_box, coordinates),
        optional(header.title.as_deref(), byte_array),
        optional(header.creator.as_deref(), byte_array),
        optional(header.creation_date.as_deref(), byte_array),
        optional(header.pages.as_deref(), |n| format!("\"{n}\"")),
        optional(header.page_count.as_deref(), |n| format!("\"{n}\"")),
        header.epsf,
        optional(header.language_level.as_deref(), |n| format!("\"{n}\"")),
        custom.join(","),
    )
}

fn records(text: &str) -> BTreeMap<&str, &str> {
    let mut records = BTreeMap::new();
    for line in text
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let (path, value) = line.split_once('\t').expect("expected path TAB value");
        assert!(!value.trim().is_empty(), "missing value for {path}");
        assert!(
            records.insert(path, value).is_none(),
            "duplicate path {path}"
        );
    }
    records
}

fn fixture_paths(root: &Path, directory: &Path, inputs: &mut BTreeMap<String, PathBuf>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            fixture_paths(root, &path, inputs);
        } else if matches!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("ps" | "eps")
        ) {
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/");
            inputs.insert(name, path);
        }
    }
}

#[test]
fn ruby_dsc_parity() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut inputs = BTreeMap::new();
    for directory in ["focused", "upstream"] {
        fixture_paths(&root, &root.join(directory), &mut inputs);
    }
    assert!(!inputs.is_empty(), "empty DSC corpus");
    let golden_text = fs::read_to_string(root.join("dsc_headers.tsv")).unwrap();
    let goldens = records(&golden_text);
    assert!(
        inputs
            .keys()
            .map(String::as_str)
            .eq(goldens.keys().copied()),
        "missing or orphan DSC golden; regenerate with scripts/ruby_tokens.rb"
    );
    let allowlist_text = fs::read_to_string(root.join("dsc_allowlist.tsv")).unwrap();
    let mut allowed = records(&allowlist_text);
    let mut failures = Vec::new();
    let (mut matched, mut seen, mut applied) = (0, 0, 0);
    for (name, path) in &inputs {
        let source = fs::read_to_string(path).expect("UTF-8 source fixture");
        let actual = match tokenize(&source) {
            Ok(tokens) => {
                let (header, counts) = Header::from_tokens(&tokens);
                seen += counts.seen;
                applied += counts.applied;
                snapshot(&header)
            }
            Err(_) => "null".into(),
        };
        let expected = goldens[name.as_str()];
        match (actual == expected, allowed.remove(name.as_str())) {
            (true, None) => matched += 1,
            (true, Some(_)) => failures.push(format!("{name}: stale DSC allowlist entry")),
            (false, Some(reason)) => eprintln!("known DSC divergence: {name}: {reason}"),
            (false, None) => failures.push(format!(
                "{name}: unlisted DSC mismatch\nRuby: {expected}\nRust: {actual}"
            )),
        }
    }
    for name in allowed.keys() {
        failures.push(format!("{name}: DSC allowlisted fixture does not exist"));
    }
    let mut output = std::io::stdout().lock();
    writeln!(output, "DSC parity: {matched}/{}", inputs.len()).unwrap();
    writeln!(output, "DSC lines: {seen} seen, {applied} applied").unwrap();
    drop(output);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
