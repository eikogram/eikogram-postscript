The `tokenize` and `dsc` targets exercise valid UTF-8 unchanged and every
input after lossy UTF-8 conversion. Lexer errors are normal results.

Run from the repository root with nightly Rust and cargo-fuzz installed:

```sh
corpus=$(mktemp -d)
cp fuzz/seeds/* "$corpus/"
cargo +nightly fuzz run tokenize "$corpus" -- -max_total_time=60 -timeout=10
cargo +nightly fuzz run dsc "$corpus" -- -max_total_time=60 -timeout=10
cargo +nightly fuzz run ffi "$corpus" -- -max_total_time=60 -timeout=10
```

The `ffi` target calls the C ABI of `eikogram-postscript-ffi` on the raw bytes: tokenize,
every token, the error, out-of-range indexes, the header, its view and custom
keys, then frees each handle once. Any panic or sanitizer fault fails the run.
`crates/eikogram-postscript-ffi/tests/replay.rs` replays every seed through this path.

CI uses a fresh corpus per target. The committed seeds are copies of files
in `crates/eikogram-postscript/tests/fixtures/focused` and `upstream`. The upstream
license is in `crates/eikogram-postscript/tests/fixtures/LICENSE.upstream`.
If a run finds a panic, add the minimized input as a named regression seed
after fixing the cause. The eikogram-postscript unit test replays every seed in both targets'
input paths. Keep working corpora and generated crash artifacts out of git.
