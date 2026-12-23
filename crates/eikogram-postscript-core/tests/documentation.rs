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
    for name in [
        "eikogram-postscript-core",
        "eikogram-postscript-ffi",
        "eikogram-postscript",
    ] {
        let item = format!("* `{}`", name);
        assert!(
            readme.lines().any(|line| line.starts_with(&item)),
            "the README Crates list must name {}",
            name
        );
    }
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
