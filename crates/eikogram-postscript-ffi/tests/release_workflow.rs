//! The release workflow must name the crate, library files and header that exist
//! in this workspace (it once kept the pre-rename `postscript-ffi` names).

use std::path::Path;

const WORKFLOW: &str = include_str!("../../../.github/workflows/artifacts.yml");
const PACKAGE: &str = env!("CARGO_PKG_NAME");

fn crate_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn workflow_selects_and_builds_the_real_package() {
    assert_eq!(PACKAGE, "eikogram-postscript-ffi");
    assert!(WORKFLOW.contains(&format!("select(.name == \"{PACKAGE}\")")));
    assert!(WORKFLOW.contains(&format!("cargo build --release -p {PACKAGE} --target")));
    assert!(
        !WORKFLOW.contains("-p postscript-ffi"),
        "stale pre-rename package name"
    );
}

#[test]
fn workflow_copies_the_header_that_exists() {
    let path = format!("crates/{PACKAGE}/include/postscript_rs.h");
    assert!(WORKFLOW.contains(&path), "workflow must copy {path}");
    assert!(crate_dir().join("include/postscript_rs.h").is_file());
}

#[test]
fn workflow_packages_libraries_named_after_the_crate() {
    let lib = PACKAGE.replace('-', "_");
    for file in [
        format!("lib{lib}.so"),
        format!("lib{lib}.dylib"),
        format!("lib{lib}.a"),
        format!("{lib}.dll"),
        format!("{lib}.dll.lib"),
        format!("{lib}.lib"),
    ] {
        assert!(WORKFLOW.contains(&file), "workflow must package {file}");
    }
    assert!(
        !WORKFLOW.contains("libpostscript_ffi") && !WORKFLOW.contains(" postscript_ffi."),
        "stale pre-rename library name"
    );
}
