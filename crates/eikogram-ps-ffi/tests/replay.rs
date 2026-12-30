#[path = "../../../fuzz/ffi_exercise.rs"]
mod ffi_exercise;

#[test]
fn replays_seed_corpus_through_the_c_abi() {
    let seeds = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds");
    assert!(replay_directory(&seeds) > 0);
}

#[test]
fn replays_regressions_through_the_c_abi() {
    let regressions =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/regressions");
    match std::fs::metadata(&regressions) {
        // The directory is created when the first minimized regression is committed.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => panic!("inspect {}: {error}", regressions.display()),
        Ok(_) => {}
    }
    replay_directory(&regressions);
}

fn replay_directory(directory: &std::path::Path) -> usize {
    let mut count = 0;
    let entries = std::fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("read {}: {error}", directory.display()));
    let mut paths: Vec<_> = entries
        .map(|entry| entry.expect("read replay entry").path())
        .collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            count += replay_directory(&path);
            continue;
        }
        let bytes = std::fs::read(&path).unwrap_or_else(|error| {
            panic!("read replay input {}: {error}", path.display());
        });
        eprintln!("replaying {}", path.display());
        ffi_exercise::exercise_ffi(&bytes);
        count += 1;
    }
    count
}
