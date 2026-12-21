use eikogram_postscript_core::{
    serialize::{
        emit_hex, emit_name, emit_string, format_integer, format_number, serialize,
        source_spellings,
    },
    tokenize, Token, TokenKind,
};
use std::{fs, path::Path};

fn unhex(text: &str) -> Vec<u8> {
    assert_eq!(text.len() % 2, 0, "{text}");
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

#[test]
fn ruby_literal_vectors() {
    let mut lines = include_str!("fixtures/serialize.json").lines();
    let pin = include_str!("fixtures/upstream.yml")
        .lines()
        .find_map(|line| line.strip_prefix("commit: "))
        .unwrap();
    assert_eq!(lines.next(), Some("{"));
    assert_eq!(
        lines.next().unwrap(),
        format!("  \"postscript_sha\": \"{pin}\",")
    );
    assert_eq!(lines.next(), Some("  \"vectors\": ["));
    let mut count = 0;
    // The generator emits three quoted, unescaped ASCII fields per row.
    for row in lines.by_ref().take_while(|line| *line != "  ]") {
        let row = row.trim().trim_end_matches(',');
        let fields: Vec<_> = row
            .strip_prefix("[\"")
            .and_then(|row| row.strip_suffix("\"]"))
            .unwrap()
            .split("\",\"")
            .collect();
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
        assert_eq!(actual, expected, "{row}");
        count += 1;
    }
    assert!(count > 0);
    assert_eq!(lines.next(), Some("}"));
    assert_eq!(lines.next(), None);
}

fn check_fixture(path: &Path) {
    let source = fs::read_to_string(path).unwrap();
    let tokens = match tokenize(&source) {
        Ok(tokens) => tokens,
        Err(error) => {
            let golden_path = path.with_extension(format!(
                "{}.json",
                path.extension().unwrap().to_str().unwrap()
            ));
            let golden = fs::read_to_string(golden_path).unwrap();
            // All lexer messages use printable ASCII, including escaped
            // descriptions of offending bytes. Debug quotes and escapes
            // printable ASCII the same way as the parity golden generator.
            assert!(error.message.bytes().all(|byte| (32..=126).contains(&byte)));
            assert_eq!(
                golden,
                format!(
                    "{{\"error\":{{\"message\":{:?},\"line\":{},\"column\":{}}}}}\n",
                    error.message, error.source_position.0, error.source_position.1
                ),
                "{}",
                path.display()
            );
            return;
        }
    };
    let output = serialize(&tokens, Some(&source)).unwrap();
    let round_trip = tokenize(&output)
        .unwrap_or_else(|error| panic!("{}: serialized text: {error}", path.display()));
    assert_eq!(tokens.len(), round_trip.len(), "{}", path.display());
    let before = source_spellings(&tokens, &source);
    let after = source_spellings(&round_trip, &output);
    for (index, (original, written)) in tokens.iter().zip(&round_trip).enumerate() {
        let context = || format!("{} token {index}", path.display());
        assert_eq!(original.kind, written.kind, "{}", context());
        assert_eq!(original.value, written.value, "{}", context());
        assert_eq!(original.literal, written.literal, "{}", context());
        assert_eq!(
            before[index].expect("original token spelling"),
            after[index].expect("written token spelling"),
            "{}",
            context()
        );
    }
}

fn check_directory(path: &Path) -> usize {
    let mut count = 0;
    for entry in fs::read_dir(path).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            count += check_directory(&path);
        } else if matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("ps" | "eps")
        ) {
            check_fixture(&path);
            count += 1;
        }
    }
    count
}

#[test]
fn every_parity_fixture_round_trips_or_reports_its_lex_error() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for directory in ["focused", "upstream"] {
        assert!(check_directory(&fixtures.join(directory)) > 0);
    }
}

#[test]
fn token_writer_keeps_source_spellings() {
    let source = r"1.50 16#FF 2#101 1e3 \name (\377) <F a>";
    let tokens = tokenize(source).unwrap();
    assert_eq!(
        serialize(&tokens, Some(source)).unwrap(),
        "1.50\n16#FF\n2#101\n1e3\n\\name\n(\\377)\n<F a>\n"
    );
}

#[test]
fn token_writer_octal_escapes_a_string_built_from_bytes() {
    let token = Token {
        kind: TokenKind::String,
        value: vec![0xff, 0, 0x80],
        literal: false,
        line: 1,
        column: 1,
    };
    for source in [None, Some("(different value)")] {
        let output = serialize(std::slice::from_ref(&token), source).unwrap();
        assert_eq!(output, "(\\377\\000\\200)\n");
        assert_eq!(tokenize(&output).unwrap(), std::slice::from_ref(&token));
    }
}
