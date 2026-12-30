#[test]
fn readme_lists_every_published_crate() {
    let readme = include_str!("../../../README.adoc");
    for name in ["eikogram-postscript", "eikogram-postscript-ffi"] {
        let item = format!("* `{name}`");
        assert!(
            readme.lines().any(|line| line.starts_with(&item)),
            "the README Crates list must include {name}"
        );
    }
    assert!(
        !readme.contains("eikogram-postscript-core"),
        "the README must not name the folded-away eikogram-postscript-core crate"
    );
}

#[test]
fn readme_roadmap_lists_every_work_item_with_evidence() {
    let readme = lf(include_str!("../../../README.adoc"));
    let table = readme
        .split("=== Roadmap status")
        .nth(1)
        .and_then(|rest| rest.split("\n|===").nth(1))
        .expect("the README must have a Roadmap status table");
    let rows: Vec<&str> = table.split("\n\n").map(str::trim).collect();
    for (item, evidence) in [
        ("Position statement", "Position section"),
        ("Token-stream parity", "--test parity"),
        ("DSC header parity", "--test dsc_parity"),
        ("Operator vocabulary", "--test vocabulary_coverage"),
        (
            "Canonical literal serialization",
            "--test serialize_vectors",
        ),
        ("C ABI", "--test abi"),
        ("Fuzzing", "fuzz.yml"),
        ("Sanitizer", "sanitizers.yml"),
        ("Performance and memory", "perf.yml"),
        ("OS and architecture", "ci.yml"),
        ("1.0 crates.io publishing", "release.yml` (crates.io)"),
        (
            "1.0 crates.io publishing",
            "artifacts.yml` (per-platform archives",
        ),
    ] {
        assert!(
            rows.iter()
                .any(|row| row.starts_with(&format!("| {item}")) && row.contains(evidence)),
            "the Roadmap status table needs a row for {item} citing {evidence}"
        );
    }
}

#[test]
fn readme_links_to_data_regeneration_instructions() {
    let readme = include_str!("../../../README.adoc");
    assert!(
        readme.lines().any(|line| {
            line.contains("link:data/README.adoc[") && line.to_lowercase().contains("regenerat")
        }),
        "the top-level README must link to data/README.adoc for regeneration instructions"
    );
}

#[test]
fn readme_lists_all_workspace_crates() {
    let readme = include_str!("../../../README.adoc");
    for name in ["eikogram-postscript", "eikogram-postscript-ffi"] {
        let item = format!("* `{}`", name);
        assert!(
            readme.lines().any(|line| line.starts_with(&item)),
            "the README Crates list must name {}",
            name
        );
    }
    let ffi = readme
        .lines()
        .find(|line| line.starts_with("* `eikogram-postscript-ffi`"))
        .expect("the README Crates list must name eikogram-postscript-ffi");
    assert!(
        ffi.contains("unpublished"),
        "the README must say eikogram-postscript-ffi is unpublished"
    );
}

#[test]
fn readme_plan_links_the_eikogram_issue() {
    let readme = include_str!("../../../README.adoc");
    assert!(
        readme.contains(
            "https://github.com/eikogram/eikogram-postscript/issues/1[eikogram/eikogram-postscript#1]"
        ),
        "the Plan must link eikogram/eikogram-postscript#1"
    );
    assert!(
        !readme.contains("claricle/postscript-rs#1"),
        "the README must not link claricle/postscript-rs#1"
    );
}

/// Checkouts on Windows may convert line endings to CRLF; the checks below
/// match multi-line text, so compare against LF-only text.
fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn qualification_note() -> String {
    lf(include_str!("../../../QUALIFICATION.adoc"))
}

#[test]
fn readme_links_the_qualification_note() {
    let readme = include_str!("../../../README.adoc");
    assert!(
        readme.contains("link:QUALIFICATION.adoc["),
        "the README must link QUALIFICATION.adoc"
    );
}

#[test]
fn qualification_note_gives_the_three_counters_with_values() {
    let note = qualification_note();
    for name in ["token parity", "DSC parity", "operator coverage"] {
        let prefix = format!("{name}: ");
        let value = note
            .lines()
            .find_map(|line| line.split(&prefix).nth(1).filter(|_| line.starts_with('|')))
            .unwrap_or_else(|| panic!("the note must give a value for `{name}`"));
        let (n, m) = value
            .trim()
            .trim_end_matches('|')
            .trim()
            .split_once('/')
            .unwrap_or_else(|| panic!("`{name}` must read N/M"));
        let n: u32 = n
            .parse()
            .unwrap_or_else(|_| panic!("`{name}` N must be a number"));
        let m: u32 = m
            .parse()
            .unwrap_or_else(|_| panic!("`{name}` M must be a number"));
        assert!(m > 0 && n <= m, "`{name}` {n}/{m} is not a valid counter");
    }
}

/// Ruby main moves on every Ruby commit, so a stored lag or main head would
/// go stale and fail CI with no change in this repository. The note lists
/// each fixed pin with the command that measures its lag, and nothing more.
#[test]
fn qualification_note_lists_every_pin_with_its_lag_command() {
    let note = qualification_note();
    for stale in ["commits behind main", "main @"] {
        assert!(
            !note.contains(stale),
            "the note must not store a moving fact (`{stale}`); give the command instead"
        );
    }
    let mut pins = Vec::new();
    for source in [
        include_str!("../../../data/upstream.yml"),
        include_str!("fixtures/upstream.yml"),
        include_str!("../../../scripts/ruby_tokens.gemfile.lock"),
    ] {
        let sha = source
            .split(|c: char| !c.is_ascii_hexdigit())
            .find(|word| word.len() == 40)
            .expect("each pin file names a full commit");
        if !pins.contains(&sha) {
            pins.push(sha);
        }
    }
    for pin in pins {
        assert!(
            note.lines().any(|line| line == format!("| `{pin}`")),
            "the note must list pin {pin}"
        );
        assert!(
            note.contains(&format!("git rev-list --count {pin}..origin/main")),
            "pin {pin} needs the command that measured its lag"
        );
    }
}

#[test]
fn qualification_note_gives_a_result_for_every_roadmap_row() {
    let readme = lf(include_str!("../../../README.adoc"));
    let note = qualification_note();
    let table = readme
        .split("=== Roadmap status")
        .nth(1)
        .and_then(|rest| rest.split("|===").nth(1))
        .expect("the README has a roadmap table");
    let items: Vec<&str> = table
        .split("\n\n")
        .filter_map(|block| block.lines().find(|l| l.starts_with("| ")))
        .map(|l| l.trim_start_matches("| ").trim())
        .filter(|l| !l.starts_with("Work item"))
        .collect();
    assert!(items.len() >= 9, "expected the roadmap rows, got {items:?}");
    for item in items {
        let result = note
            .lines()
            .skip_while(|line| *line != format!("| {item}"))
            .nth(1)
            .unwrap_or_else(|| panic!("the note must have a row for `{item}`"));
        assert!(
            ["| pass", "| fail", "| CI only"].contains(&result),
            "`{item}` needs pass, fail or CI only, got `{result}`"
        );
    }
}

#[test]
fn readme_does_not_claim_lone_greater_divergence_absent_from_the_allowlist() {
    let readme = include_str!("../../../README.adoc");
    let allowlist = include_str!("fixtures/allowlist.tsv");
    let listed = allowlist
        .lines()
        .any(|line| line.contains("lone-greater.ps") || line.contains("extra-greater.ps"));
    if !listed {
        assert!(
            !readme.contains("lone-`>` cases differ"),
            "README.adoc claims the lone-'>' fixtures differ, but allowlist.tsv no longer lists them"
        );
    }
}
