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
