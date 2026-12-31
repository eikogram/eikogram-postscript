//! The PostScript conformance lens: diagnostics-v1 reports over real
//! PostScript/EPS source snippets.

use eikogram::diagnostics::{Citation, Context, Report, Severity, Summary};
use eikogram_ps::conform::{
    validate, validate_at_level, validate_with_timestamp, PLRM_URI, PRODUCER_NAME,
    REQUIREMENT_GRAMMAR, REQUIREMENT_LEVEL, REQUIREMENT_UNKNOWN_NAME,
};
use eikogram_ps::Document;
use serde_json::{json, Value};

const EPS_LEVEL_1: &str = include_str!("fixtures/upstream/eps2svg/img.eps");
const GUIDE_RECTFILL_URI: &str = "https://github.com/eikogram/eikogram-ps-guide/blob/c45f337f0112acc6a771cdc101a663858d23ee12/docs/commands/references/rectfill.adoc";
const OVERRIDES_URI: &str =
    "https://github.com/eikogram/eikogram-ps-ruby/blob/v0.2.9/data/operator_overrides.yml";

fn kinds(report: &Report) -> Vec<&str> {
    report
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect()
}

fn context(pairs: &[(&str, Value)]) -> Context {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect()
}

fn profile_citation(level: u32) -> Citation {
    Citation::new(PLRM_URI).with_label(format!("PLRM 3rd ed.: LanguageLevel {level}"))
}

fn guide_citation(keyword: &str, level: u32) -> Citation {
    Citation::new(format!(
        "https://github.com/eikogram/eikogram-ps-guide/blob/c45f337f0112acc6a771cdc101a663858d23ee12/docs/commands/references/{keyword}.adoc"
    ))
    .with_label(format!(
        "PostScript Language Guide: {keyword}, LanguageLevel {level}"
    ))
}

fn override_citation(keyword: &str, level: u32, reason: &str) -> Citation {
    Citation::new(OVERRIDES_URI).with_label(format!("{reason}: {keyword}, LanguageLevel {level}"))
}

#[test]
fn valid_programs_pass_at_levels_one_two_and_three() {
    let level1 = validate(b"0 0 moveto 10 10 lineto stroke", Some(1));
    assert!(level1.is_valid());
    assert!(level1.diagnostics().is_empty());
    assert_eq!(level1.producer.name, PRODUCER_NAME);
    assert_eq!(level1.producer.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(level1.profile.id, "postscript-level-1");
    assert_eq!(level1.profile.citations, vec![profile_citation(1)]);
    assert_eq!(
        level1.summary,
        Summary {
            errors: 0,
            warnings: 0,
            infos: 0
        }
    );

    let level2 = validate(b"0 0 0 1 setcmykcolor", Some(2));
    assert!(level2.is_valid(), "{:?}", level2.diagnostics());
    assert!(level2.diagnostics().is_empty());
    assert_eq!(level2.profile.id, "postscript-level-2");
    assert_eq!(level2.profile.citations, vec![profile_citation(2)]);

    let level3 = validate(b"0 0 moveto shfill", Some(3));
    assert!(level3.is_valid());
    assert!(level3.diagnostics().is_empty());
    assert_eq!(level3.profile.id, "postscript-level-3");
    assert_eq!(level3.profile.citations, vec![profile_citation(3)]);

    for level in 1..=3 {
        let source = b"0 0 moveto";
        assert_eq!(
            validate_at_level(source, level),
            validate(source, Some(level))
        );
    }

    let empty = validate(b"", None);
    assert!(empty.is_valid());
    assert!(empty.diagnostics().is_empty());
    assert_eq!(empty.profile.id, "postscript-level-3");
    assert_eq!(empty.profile.citations, vec![profile_citation(3)]);
}

#[test]
fn level_two_operator_under_level_one_is_a_level_error() {
    let report = validate(b"0 0 moveto setcmykcolor", Some(1));
    assert!(!report.is_valid());
    assert_eq!(kinds(&report), vec!["level"]);
    assert_eq!(
        report.summary,
        Summary {
            errors: 1,
            warnings: 0,
            infos: 0
        }
    );

    let diagnostic = report.diagnostics().first().expect("one finding");
    assert_eq!(diagnostic.severity, Severity::Error);
    assert_eq!(diagnostic.code, "level");
    assert_eq!(diagnostic.requirement_id, REQUIREMENT_LEVEL);
    assert_eq!(
        diagnostic.message,
        "setcmykcolor is Level 2; this program targets Level 1"
    );
    assert_eq!(
        diagnostic.remediation.as_deref(),
        Some("declare %%LanguageLevel: 2 or remove setcmykcolor")
    );
    assert_eq!(
        diagnostic.context,
        context(&[
            ("keyword", json!("setcmykcolor")),
            ("required_level", json!(2)),
            ("target_level", json!(1)),
        ])
    );
    assert_eq!(
        diagnostic.citations,
        vec![guide_citation("setcmykcolor", 2)]
    );
    assert!(diagnostic.location.is_none());
}

#[test]
fn level_three_operator_under_level_two_uses_the_header_and_override_citation() {
    let source = b"%!PS\n%%LanguageLevel: 2\n0 0 moveto shfill\n";
    let report = validate(source, None);

    assert_eq!(report.profile.id, "postscript-level-2");
    assert_eq!(report.profile.citations, vec![profile_citation(2)]);
    assert!(!report.is_valid());
    assert_eq!(kinds(&report), vec!["level"]);

    let diagnostic = report.diagnostics().first().expect("one finding");
    assert_eq!(diagnostic.severity, Severity::Error);
    assert_eq!(diagnostic.requirement_id, REQUIREMENT_LEVEL);
    assert_eq!(
        diagnostic.message,
        "shfill is Level 3; this program targets Level 2"
    );
    assert_eq!(
        diagnostic.context,
        context(&[
            ("keyword", json!("shfill")),
            ("required_level", json!(3)),
            ("target_level", json!(2)),
        ])
    );
    assert_eq!(
        diagnostic.remediation.as_deref(),
        Some("declare %%LanguageLevel: 3 or remove shfill")
    );
    assert_eq!(
        diagnostic.citations,
        vec![override_citation(
            "shfill",
            3,
            "Named only on level-3.adoc; PLRM 3rd ed.: LanguageLevel 3; Guide gap: eikogram/eikogram-ps-guide#11"
        )]
    );

    let currentglobal = validate(b"currentglobal", Some(1));
    let diagnostic = currentglobal.diagnostics().first().expect("one finding");
    assert_eq!(
        diagnostic.message,
        "currentglobal is Level 2; this program targets Level 1"
    );
    assert_eq!(
        diagnostic.citations,
        vec![override_citation(
            "currentglobal",
            2,
            "Named only on level-2.adoc; no Guide category for VM operators; PLRM 3rd ed.: LanguageLevel 2; Guide gap: eikogram/eikogram-ps-guide#11"
        )]
    );
}

#[test]
fn language_level_header_selects_the_profile() {
    let cases: &[(&[u8], &str, Option<&str>)] = &[
        (
            b"%!PS\n%%LanguageLevel: 1\nsetcmykcolor",
            "postscript-level-1",
            Some("setcmykcolor is Level 2; this program targets Level 1"),
        ),
        (
            b"%!PS\n%%LanguageLevel: 2\nshfill",
            "postscript-level-2",
            Some("shfill is Level 3; this program targets Level 2"),
        ),
        (
            b"%!PS\n%%LanguageLevel: 3\nshfill",
            "postscript-level-3",
            None,
        ),
        (b"%!PS\nshfill", "postscript-level-3", None),
        (
            b"%!PS\n%%LanguageLevel: 0\nshfill",
            "postscript-level-3",
            None,
        ),
        (
            b"%!PS\n%%LanguageLevel: 4\nshfill",
            "postscript-level-3",
            None,
        ),
        (
            b"%!PS\n%%LanguageLevel: 02\nshfill",
            "postscript-level-2",
            Some("shfill is Level 3; this program targets Level 2"),
        ),
        (
            b"%!PS\n%%LanguageLevel: 2\n%%EndComments\nshfill",
            "postscript-level-2",
            Some("shfill is Level 3; this program targets Level 2"),
        ),
        // The header ends at %%EndComments: a later %%LanguageLevel is body text.
        (
            b"%!PS\n%%EndComments\n%%LanguageLevel: 2\nshfill",
            "postscript-level-3",
            None,
        ),
        // Code before %%LanguageLevel ends the header too.
        (
            b"72 740 moveto\n%%LanguageLevel: 2\nshfill",
            "postscript-level-3",
            None,
        ),
        (
            b"%!PS-Adobe-3.0 EPSF-3.0\n%%LanguageLevel: 1\nsetcmykcolor",
            "postscript-level-1",
            Some("setcmykcolor is Level 2; this program targets Level 1"),
        ),
    ];

    for (source, profile, message) in cases {
        let report = validate(source, None);
        assert_eq!(
            report.profile.id,
            *profile,
            "{:?}",
            String::from_utf8_lossy(source)
        );
        match message {
            Some(message) => {
                assert!(!report.is_valid());
                assert_eq!(
                    report
                        .diagnostics()
                        .first()
                        .map(|diagnostic| diagnostic.message.as_str()),
                    Some(*message),
                    "{:?}",
                    String::from_utf8_lossy(source)
                );
            }
            None => {
                assert!(
                    report.is_valid(),
                    "{:?}: {:?}",
                    String::from_utf8_lossy(source),
                    report.diagnostics()
                );
                assert!(report.diagnostics().is_empty());
            }
        }
    }

    // An explicit level always overrides the header.
    let explicit = validate(b"%!PS\n%%LanguageLevel: 2\nshfill", Some(1));
    assert_eq!(explicit.profile.id, "postscript-level-1");
    assert_eq!(
        explicit
            .diagnostics()
            .first()
            .map(|diagnostic| diagnostic.message.as_str()),
        Some("shfill is Level 3; this program targets Level 1")
    );
    let relaxed = validate(b"%!PS\n%%LanguageLevel: 1\nshfill", Some(3));
    assert!(relaxed.is_valid());
    assert_eq!(relaxed.profile.id, "postscript-level-3");

    // A level outside 1..=3 is ignored and falls back to the header.
    let invalid_explicit = validate(b"%!PS\n%%LanguageLevel: 2\nshfill", Some(4));
    assert_eq!(invalid_explicit.profile.id, "postscript-level-2");
    let defaulted = validate(b"shfill", Some(0));
    assert!(defaulted.is_valid());
    assert_eq!(defaulted.profile.id, "postscript-level-3");

    // The real EPS fixture declares LanguageLevel 1 and parses.
    let eps = validate(EPS_LEVEL_1.as_bytes(), None);
    assert_eq!(eps.profile.id, "postscript-level-1");
    assert!(!kinds(&eps).contains(&"grammar"));
}

#[test]
fn grammar_errors_carry_line_column_offset_and_engine_context() {
    let report = validate(b"{ unclosed", Some(1));
    assert!(!report.is_valid());
    assert_eq!(kinds(&report), vec!["grammar"]);
    assert_eq!(
        report.summary,
        Summary {
            errors: 1,
            warnings: 0,
            infos: 0
        }
    );

    let diagnostic = report.diagnostics().first().expect("one finding");
    let expected_message = Document::parse_bytes(b"{ unclosed")
        .expect_err("the source has unbalanced braces")
        .to_string();
    assert_eq!(diagnostic.severity, Severity::Error);
    assert_eq!(diagnostic.code, "grammar");
    assert_eq!(diagnostic.requirement_id, REQUIREMENT_GRAMMAR);
    assert_eq!(diagnostic.message, expected_message);
    assert!(diagnostic.remediation.is_none());
    assert!(diagnostic.location.is_none());
    assert_eq!(diagnostic.citations, report.profile.citations);
    assert_eq!(diagnostic.citations, vec![profile_citation(1)]);
    assert_eq!(
        diagnostic.context,
        context(&[
            ("line", json!(1)),
            ("column", json!(1)),
            ("offset", json!(0)),
            ("rule", json!(null)),
            ("expected", json!([])),
            ("engine", json!("rust")),
        ])
    );

    let multiline = validate("1 2\n é)".as_bytes(), Some(2));
    let diagnostic = multiline.diagnostics().first().expect("one finding");
    assert_eq!(
        diagnostic.message,
        "unbalanced ')' outside a string literal"
    );
    assert_eq!(
        diagnostic.context,
        context(&[
            ("line", json!(2)),
            ("column", json!(4)),
            ("offset", json!(7)),
            ("rule", json!(null)),
            ("expected", json!([])),
            ("engine", json!("rust")),
        ])
    );
    assert_eq!(multiline.profile.id, "postscript-level-2");

    let hex = validate(b"<4g>", Some(1));
    let diagnostic = hex.diagnostics().first().expect("one finding");
    assert_eq!(
        diagnostic.message,
        "invalid hex digit \"g\" in a hex string"
    );
    assert_eq!(
        diagnostic.context,
        context(&[
            ("line", json!(1)),
            ("column", json!(3)),
            ("offset", json!(2)),
            ("rule", json!(null)),
            ("expected", json!([])),
            ("engine", json!("rust")),
        ])
    );

    // Grammar errors stop validation before model checks run.
    let stopped = validate(b"{ unclosed shfill mystery_name", Some(1));
    assert_eq!(kinds(&stopped), vec!["grammar"]);
    assert!(!stopped.is_valid());

    // With invalid grammar the header is not consulted: explicit level or 3.
    let defaulted = validate(b"%!PS\n%%LanguageLevel: 2\n{ unclosed", None);
    assert_eq!(defaulted.profile.id, "postscript-level-3");
    assert_eq!(defaulted.diagnostics().len(), 1);
    let explicit = validate(b"%!PS\n%%LanguageLevel: 2\n{ unclosed", Some(1));
    assert_eq!(explicit.profile.id, "postscript-level-1");
    assert_eq!(explicit.diagnostics().len(), 1);
}

#[test]
fn unknown_names_are_warnings_exempted_by_def_bindings() {
    let report = validate(b"mystery_name", Some(1));
    assert!(report.is_valid());
    assert_eq!(kinds(&report), vec!["unknown-name"]);
    assert_eq!(
        report.summary,
        Summary {
            errors: 0,
            warnings: 1,
            infos: 0
        }
    );
    let diagnostic = report.diagnostics().first().expect("one finding");
    assert_eq!(diagnostic.severity, Severity::Warning);
    assert_eq!(diagnostic.code, "unknown-name");
    assert_eq!(diagnostic.requirement_id, REQUIREMENT_UNKNOWN_NAME);
    assert_eq!(diagnostic.message, "Unknown name: mystery_name");
    assert_eq!(
        diagnostic.context,
        context(&[("keyword", json!("mystery_name"))])
    );
    assert!(diagnostic.citations.is_empty());
    assert!(diagnostic.remediation.is_none());

    let ordered = validate(b"bar { foo [ { baz bar } ] } foo", Some(1));
    assert_eq!(
        ordered
            .diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>(),
        vec![
            "Unknown name: bar",
            "Unknown name: foo",
            "Unknown name: baz"
        ]
    );

    for source in [
        "/p { 1 } def p /x 5 def x",
        "/x 5 def x",
        "/p { x p } def /x 5 def p",
        "{ /x 5 def } x",
        "/x 1 2 add def x",
        "/flag true def flag",
    ] {
        let report = validate(source.as_bytes(), Some(1));
        assert!(
            report.diagnostics().is_empty(),
            "{source:?}: {:?}",
            report.diagnostics()
        );
        assert!(report.is_valid());
    }

    let mix = validate(b"/x 5 def x foo", Some(1));
    assert_eq!(
        mix.diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>(),
        vec!["Unknown name: foo"]
    );

    // Literal names are not operators and do not bind anything.
    let literal = validate(b"/foo foo", Some(1));
    assert_eq!(
        literal
            .diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>(),
        vec!["Unknown name: foo"]
    );

    // A malformed operand count leaves no binding, as in the Ruby lens.
    let malformed = validate(b"/x 1 add def x", Some(1));
    assert_eq!(
        malformed
            .diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>(),
        vec!["Unknown name: x"]
    );
}

#[test]
fn level_checks_walk_composites_and_respect_user_procedures() {
    let procedure_body = validate(b"/myproc { shfill } def myproc", Some(1));
    assert_eq!(kinds(&procedure_body), vec!["level"]);
    assert_eq!(
        procedure_body
            .diagnostics()
            .first()
            .map(|diagnostic| diagnostic.message.as_str()),
        Some("shfill is Level 3; this program targets Level 1")
    );

    let shadowed = validate(b"/shfill { } def shfill", Some(1));
    assert!(shadowed.is_valid());
    assert!(shadowed.diagnostics().is_empty());

    let non_procedure_binding = validate(b"/shfill 5 def shfill", Some(1));
    assert_eq!(kinds(&non_procedure_binding), vec!["level"]);

    let composites = validate(b"{ shfill } [ { 0 0 0 1 setcmykcolor } ]", Some(1));
    assert_eq!(kinds(&composites), vec!["level", "level"]);
    assert_eq!(
        composites
            .diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>(),
        vec![
            "shfill is Level 3; this program targets Level 1",
            "setcmykcolor is Level 2; this program targets Level 1"
        ]
    );

    let nested_scope = validate(b"{ /shfill { } def shfill } shfill", Some(1));
    assert_eq!(kinds(&nested_scope), vec!["level"]);
    assert_eq!(
        nested_scope
            .diagnostics()
            .first()
            .map(|diagnostic| diagnostic.message.as_str()),
        Some("shfill is Level 3; this program targets Level 1")
    );

    let dictionary = validate(b"<< /a shfill >> pop", Some(1));
    assert_eq!(kinds(&dictionary), vec!["level"]);

    let both = validate(b"0 0 moveto shfill", Some(1));
    assert_eq!(
        both.summary,
        Summary {
            errors: 1,
            warnings: 0,
            infos: 0
        }
    );
    assert_eq!(both.diagnostics().len(), 1);
}

#[test]
fn diagnostics_are_ordered_level_findings_then_unknown_names() {
    let report = validate(b"mystery_name shfill foo", Some(1));
    assert_eq!(
        report
            .diagnostics()
            .iter()
            .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.message.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("level", "shfill is Level 3; this program targets Level 1"),
            ("unknown-name", "Unknown name: mystery_name"),
            ("unknown-name", "Unknown name: foo"),
        ]
    );
    assert_eq!(
        report.summary,
        Summary {
            errors: 1,
            warnings: 2,
            infos: 0
        }
    );

    let levels = validate(b"shfill currentglobal", Some(1));
    assert_eq!(
        levels
            .diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>(),
        vec![
            "shfill is Level 3; this program targets Level 1",
            "currentglobal is Level 2; this program targets Level 1",
        ]
    );
    assert!(levels
        .diagnostics()
        .iter()
        .all(|diagnostic| diagnostic.requirement_id == REQUIREMENT_LEVEL));
}

#[test]
fn reports_are_deterministic_and_round_trip_through_diagnostics_v1() {
    for (source, level) in [
        (&b"0 0 moveto shfill"[..], Some(1)),
        (b"mystery_name shfill foo", Some(1)),
        (b"{ unclosed", Some(1)),
        (b"%!PS\n%%LanguageLevel: 2\nshfill", None),
        (b"0 0 moveto", Some(3)),
    ] {
        let first = validate(source, level);
        let second = validate(source, level);
        assert_eq!(first, second);
        let json = first.to_json();
        assert_eq!(json, second.to_json());
        assert!(json.ends_with("}\n"));

        let value: Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["producer"]["name"], "eikogram-ps");
        assert_eq!(value["producer"]["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(value["profile"]["id"], first.profile.id);
        assert_eq!(value["valid"], first.valid);
        assert_eq!(value["summary"]["errors"], first.summary.errors);
        assert_eq!(value["summary"]["warnings"], first.summary.warnings);
        assert_eq!(value["summary"]["infos"], first.summary.infos);
        assert!(value.get("timestamp").is_none());
        assert!(first.timestamp.is_none());

        let parsed = Report::from_json(&json).expect("diagnostics-v1 round trip");
        assert_eq!(parsed, first);
        assert!(first.validate().is_ok());
        assert!(!json.contains("\"location\""));
    }

    let mixed = validate(b"mystery_name shfill foo", Some(1));
    let value: Value = serde_json::from_str(&mixed.to_json()).expect("valid JSON");
    assert_eq!(value["valid"], false);
    assert_eq!(
        value["summary"],
        json!({"errors": 1, "warnings": 2, "infos": 0})
    );
    let first = &value["diagnostics"][0];
    assert_eq!(first["severity"], "error");
    assert_eq!(first["kind"], "level");
    assert_eq!(first["requirement_id"], REQUIREMENT_LEVEL);
    assert_eq!(
        first["message"],
        "shfill is Level 3; this program targets Level 1"
    );
    assert_eq!(
        first["remediation"],
        "declare %%LanguageLevel: 3 or remove shfill"
    );
    assert_eq!(
        first["context"],
        json!({"keyword": "shfill", "required_level": 3, "target_level": 1})
    );
    assert_eq!(first["citations"][0]["uri"], OVERRIDES_URI);
    let second = &value["diagnostics"][1];
    assert_eq!(second["severity"], "warning");
    assert_eq!(second["kind"], "unknown-name");
    assert_eq!(second["requirement_id"], REQUIREMENT_UNKNOWN_NAME);
    assert_eq!(second["context"], json!({"keyword": "mystery_name"}));
    assert_eq!(second["citations"], json!([]));

    let grammar = validate(b"{ unclosed", Some(1));
    let value: Value = serde_json::from_str(&grammar.to_json()).expect("valid JSON");
    let first = &value["diagnostics"][0];
    assert_eq!(first["kind"], "grammar");
    assert_eq!(first["requirement_id"], REQUIREMENT_GRAMMAR);
    assert_eq!(
        first["context"],
        json!({
            "line": 1,
            "column": 1,
            "offset": 0,
            "rule": null,
            "expected": [],
            "engine": "rust"
        })
    );
    assert_eq!(first["citations"], value["profile"]["citations"]);

    // Caller-supplied timestamps are attached; the lens never defaults one.
    assert!(validate(b"0 0 moveto", Some(1)).timestamp.is_none());
    let timestamped = validate_with_timestamp(b"0 0 moveto", Some(1), Some("2026-10-24T12:00:00Z"));
    assert_eq!(
        timestamped.timestamp.as_deref(),
        Some("2026-10-24T12:00:00Z")
    );
    assert!(timestamped.validate().is_ok());
    assert!(timestamped
        .to_json()
        .contains("\"timestamp\": \"2026-10-24T12:00:00Z\""));
    assert!(validate_with_timestamp(b"0 0 moveto", Some(1), None)
        .timestamp
        .is_none());
}

#[test]
fn guide_citations_use_the_pinned_guide_uri() {
    let report = validate(b"0 0 60 60 rectfill", Some(1));
    let diagnostic = report.diagnostics().first().expect("one finding");
    assert_eq!(
        diagnostic.message,
        "rectfill is Level 2; this program targets Level 1"
    );
    assert_eq!(diagnostic.citations, vec![guide_citation("rectfill", 2)]);
    assert_eq!(diagnostic.citations[0].uri, GUIDE_RECTFILL_URI);
    assert_eq!(
        diagnostic.citations[0].label.as_deref(),
        Some("PostScript Language Guide: rectfill, LanguageLevel 2")
    );
}
