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
            "https://github.com/eikogram/eikogram-postscript-rs/issues/1[eikogram/eikogram-postscript-rs#1]"
        ),
        "the Plan must link eikogram/eikogram-postscript-rs#1"
    );
    assert!(
        !readme.contains("claricle/postscript-rs#1"),
        "the README must not link claricle/postscript-rs#1"
    );
}
