use criterion::{black_box, criterion_group, criterion_main, Criterion, SamplingMode, Throughput};
use eikogram_postscript_core::tokenize;

fn benchmarks(c: &mut Criterion) {
    let small = include_str!("../tests/fixtures/upstream/ps2svg/new_tests/01_paths.ps");
    let medium = include_str!("../tests/fixtures/upstream/ps2svg/file.ps");
    // Separate complete documents with LF so a trailing comment cannot swallow
    // the next document. Input construction is outside the timed region.
    let large = format!("{medium}\n").repeat(197);
    let mut group = c.benchmark_group("tokenize");
    // Equal-sized samples keep short early samples from dominating the mean
    // when a shared runner briefly stalls.
    group.sampling_mode(SamplingMode::Flat);
    for (name, source) in [("small", small), ("5kb", medium), ("1mb", large.as_str())] {
        assert!(!tokenize(source).unwrap().is_empty());
        group.throughput(Throughput::Bytes(source.len() as u64));
        group.bench_function(name, |b| {
            // Include allocation and destruction of the complete token stream.
            b.iter(|| black_box(tokenize(black_box(source)).unwrap()));
        });
    }
    group.finish();
}

criterion_group!(benches, benchmarks);
criterion_main!(benches);
