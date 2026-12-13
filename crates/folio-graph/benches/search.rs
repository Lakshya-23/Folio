//! Hybrid search (Relate vector index + full-text index, RRF) over a synthetic corpus.
//! `cargo bench -p folio-graph`

use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use folio_graph::embed::{Embedder, HashEmbedder};
use folio_graph::{Exec, Graph, Label, SearchOpts, hybrid_search};
use serde_json::json;

const WORDS: &[&str] = &[
    "hotel",
    "room",
    "breakfast",
    "budget",
    "catering",
    "vegetarian",
    "bus",
    "deposit",
    "cancelled",
    "confirmed",
    "venue",
    "library",
    "garden",
    "policy",
    "approval",
    "invoice",
    "team",
    "offsite",
    "workshop",
    "intern",
];

fn bench(c: &mut Criterion) {
    let e = HashEmbedder::new(384);
    let mut g = c.benchmark_group("hybrid_search");
    g.sample_size(30);
    for &n in &[1_000usize, 5_000] {
        let dir =
            std::env::temp_dir().join(format!("folio-bench-search-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let graph = Graph::open(&dir.join("s.rl"), 384).unwrap();
        graph
            .write_sync(|tx| {
                for i in 0..n {
                    let text: Vec<&str> = (0..8)
                        .map(|j| WORDS[(i * 7 + j * 13 + i / 3) % WORDS.len()])
                        .collect();
                    let text = format!("doc {i}: {}", text.join(" "));
                    let v = e.embed_one(&text)?;
                    tx.create(
                        Label::Doc,
                        json!({"session": "s", "text": text, "embedding": v}),
                    )?;
                }
                Ok::<_, folio_graph::GraphError>(())
            })
            .unwrap();
        let q = "was the breakfast policy approved for the cancelled room";
        let qv = e.embed_one(q).unwrap();
        let opts = SearchOpts::new(&[Label::Doc], 10).session("s");
        g.bench_with_input(BenchmarkId::from_parameter(n), &n, |b, _| {
            b.iter(|| black_box(hybrid_search(&graph, q, &qv, &opts).unwrap()))
        });
    }
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
