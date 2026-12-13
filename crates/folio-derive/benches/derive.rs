//! Derive engine: incremental update after one fact change vs recomputing everything.
//! `cargo bench -p folio-derive`

use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use folio_derive::{Derive, FactOp, NewFact, Retraction, RuleSpec};
use folio_graph::Graph;
use serde_json::json;

const S: &str = "bench";

fn setup(reservations: usize, rooms: usize) -> Derive {
    let dir = std::env::temp_dir().join(format!(
        "folio-bench-derive-{}-{reservations}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let d = Derive::new(Graph::open(&dir.join("b.rl"), 16).unwrap(), None)
        .with_now("2026-06-30T00:00:00.000Z");
    let rule = |j| RuleSpec::from_json(&j).unwrap();
    d.add_rule(
        S,
        rule(
            json!({"name": "rooms_booked", "kind": "count", "match": {"predicate": "has_room"},
        "key": "rooms_booked:{subject}"}),
        ),
        None,
        None,
    )
    .unwrap();
    d.add_rule(
        S,
        rule(
            json!({"name": "free_breakfast", "kind": "expr", "inputs": ["rooms_booked:{subject}"],
        "expr": "rooms_booked >= 3", "key": "free_breakfast:{subject}"}),
        ),
        None,
        None,
    )
    .unwrap();
    d.add_rule(
        S,
        rule(
            json!({"name": "total_rooms", "kind": "count", "match": {"predicate": "has_room"},
        "group_by": "none", "key": "total_rooms"}),
        ),
        None,
        None,
    )
    .unwrap();
    let ops: Vec<FactOp> = (0..reservations)
        .flat_map(|r| {
            (0..rooms).map(move |n| {
                FactOp::Assert(NewFact {
                    subject: format!("R{r}"),
                    predicate: "has_room".into(),
                    object: Some(format!("{r}-{n}")),
                    valid_from: Some("2026-06-01T00:00:00.000Z".into()),
                    ..Default::default()
                })
            })
        })
        .collect();
    for chunk in ops.chunks(200) {
        d.apply(S, chunk).unwrap();
    }
    d
}

fn bench(c: &mut Criterion) {
    let mut g = c.benchmark_group("derive");
    g.sample_size(20);
    for &n in &[50usize, 200] {
        let d = setup(n, 3);
        let mut i = 0u64;
        // One implicit change (cancel a room, then re-add it) → stale propagation + recompute of
        // rooms_booked, free_breakfast and total_rooms only.
        g.bench_with_input(BenchmarkId::new("incremental_one_change", n), &n, |b, _| {
            b.iter(|| {
                i += 1;
                let r = format!("R{}", i % n as u64);
                let obj = format!("{}-0", i % n as u64);
                d.apply(
                    S,
                    &[FactOp::Retract(Retraction {
                        subject: r.clone(),
                        predicate: "has_room".into(),
                        object: Some(obj.clone()),
                        ..Default::default()
                    })],
                )
                .unwrap();
                black_box(
                    d.apply(
                        S,
                        &[FactOp::Assert(NewFact {
                            subject: r,
                            predicate: "has_room".into(),
                            object: Some(obj),
                            ..Default::default()
                        })],
                    )
                    .unwrap(),
                )
            })
        });
        g.bench_with_input(BenchmarkId::new("full_recompute", n), &n, |b, _| {
            b.iter(|| black_box(d.recompute(S, |_| true).unwrap()))
        });
    }
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
