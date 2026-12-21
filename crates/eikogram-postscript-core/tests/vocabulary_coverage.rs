use eikogram_postscript_core::vocabulary;
use std::collections::BTreeSet;

#[test]
fn every_vendored_operator_resolves_at_its_exported_level() {
    let data = include_str!("../../../data/operators.json");
    let rows: Vec<_> = data.lines().collect();
    assert_eq!(rows.first(), Some(&"{"));
    assert_eq!(rows.last(), Some(&"}"));
    let entries = &rows[1..rows.len() - 1];
    assert!(!entries.is_empty());
    let mut names = BTreeSet::new();
    let mut covered = 0;
    for (index, row) in entries.iter().enumerate() {
        let row = if index + 1 < entries.len() {
            row.strip_suffix(',').expect("entry separator")
        } else {
            row
        };
        let fields: Vec<_> = row.split('"').collect();
        assert_eq!(fields.len(), 3, "canonical unescaped JSON entry");
        assert_eq!(fields[0], "  ");
        let name = fields[1];
        assert!(!name.is_empty());
        assert!(name.bytes().all(|b| (33..=126).contains(&b) && b != b'\\'));
        assert!(names.insert(name), "duplicate operator {name}");
        let expected: u8 = fields[2].strip_prefix(": ").unwrap().parse().unwrap();
        assert!((1..=3).contains(&expected));
        if vocabulary::level(name) == Some(expected) {
            covered += 1;
        }
    }
    println!("operator coverage: {covered}/{}", entries.len());
    assert_eq!(covered, entries.len());
}

#[test]
fn guide_override_and_override_only_levels_match_ruby() {
    assert_eq!(vocabulary::level("add"), Some(1));
    assert_eq!(vocabulary::level("ashow"), Some(1)); // Guide level is null.
    assert_eq!(vocabulary::level("setpagedevice"), Some(2));
    assert_eq!(vocabulary::level("shfill"), Some(3));
    assert_eq!(vocabulary::level("true"), Some(1)); // Quoted YAML name.
}

#[test]
fn unknown_names_do_not_resolve() {
    for name in [
        "",
        "unknownoperator",
        "ADD",
        "/add",
        " add",
        "add ",
        "ad",
        "add\n",
    ] {
        assert_eq!(vocabulary::level(name), None, "{name:?}");
    }
}
