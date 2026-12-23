#[test]
fn readme_lists_every_published_crate() {
    let readme = include_str!("../../../README.adoc");
    for name in [
        "eikogram-postscript-core",
        "eikogram-postscript-ffi",
        "eikogram-postscript",
    ] {
        let item = format!("* `{name}`");
        assert!(
            readme.lines().any(|line| line.starts_with(&item)),
            "the README Crates list must include {name}"
        );
    }
}

#[test]
fn readme_roadmap_lists_every_work_item_with_evidence() {
    let readme = include_str!("../../../README.adoc");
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
        ("1.0 crates.io publishing", "publish.yml"),
        ("1.0 crates.io publishing", "release.yml"),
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
