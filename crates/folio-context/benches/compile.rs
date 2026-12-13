//! Context compiler: one turn's working set (sections, scoring, packing, snapshot write).
//! `cargo bench -p folio-context`

use std::hint::black_box;
use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};
use folio_context::{CompileInput, Compiler};
use folio_core::config::Context;
use folio_graph::embed::{Embedder, HashEmbedder};
use folio_graph::{Exec, Graph, Label, Rel};
use folio_llm::Message;
use serde_json::json;

fn bench(c: &mut Criterion) {
    let dir = std::env::temp_dir().join(format!("folio-bench-compile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let g = Graph::open(&dir.join("c.rl"), 384).unwrap();
    let e = Arc::new(HashEmbedder::new(384));
    let (goal, sub) = g
        .write_sync(|tx| {
            let s = tx.create(Label::Session, json!({"id": "s"}))?;
            let goal = tx.create(Label::Goal, json!({"session": s, "text": "plan the offsite"}))?;
            let mut first = String::new();
            for i in 0..5 {
                let t = format!("subgoal {i}: check rooms, catering and budget");
                let id = tx.create(Label::Subgoal, json!({"session": "s", "text": t, "status": "open", "order": i,
                    "embedding": e.embed_one(&t)?}))?;
                tx.link((Label::Goal, &goal), Rel::Decomposes, (Label::Subgoal, &id), json!({"order": i}))?;
                for j in 0..20 {
                    let ct = format!("claim {i}-{j}: reservation R{j} holds {} rooms", j % 4);
                    let cid = tx.create(Label::Claim, json!({"session": "s", "text": ct, "embedding": e.embed_one(&ct)?}))?;
                    tx.link((Label::Claim, &cid), Rel::Answers, (Label::Subgoal, &id), json!(null))?;
                }
                if i == 0 {
                    first = id;
                }
            }
            for j in 0..200 {
                let t = format!("rooms_booked:R{j} = {}", j % 5);
                tx.create(Label::Derived, json!({"session": "s", "key": format!("rooms_booked:R{j}"), "grp": format!("R{j}"),
                    "value_json": (j % 5).to_string(), "text": t, "embedding": e.embed_one(&t)?}))?;
            }
            Ok::<_, folio_graph::GraphError>((goal, first))
        })
        .unwrap();
    let compiler = Compiler::new(g, e, Context::default());
    let recent: Vec<Message> = (0..30)
        .map(|i| {
            if i % 2 == 0 {
                Message::user(format!("turn {i}: what about R{i}?"))
            } else {
                Message::assistant("x ".repeat(200))
            }
        })
        .collect();
    let input = CompileInput {
        session: "s".into(),
        system: "You are a Folio agent.".into(),
        goal_id: Some(goal),
        active_subgoal: Some(sub),
        focus: "does reservation R7 get free breakfast".into(),
        recent,
        ..Default::default()
    };
    let mut grp = c.benchmark_group("context");
    grp.sample_size(20);
    grp.bench_function("compile_turn", |b| {
        b.iter(|| black_box(compiler.compile(&input).unwrap()))
    });
    grp.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
