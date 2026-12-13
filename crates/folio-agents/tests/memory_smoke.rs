//! M4 smoke (no network): mock extractor + answer model, hash embeddings.

use std::sync::Arc;

use folio_agents::{AskOpts, EventIn, IngestOpts, Memory};
use folio_core::Config;
use folio_graph::Graph;
use folio_graph::embed::HashEmbedder;
use folio_llm::{Llm, MockProvider};
use serde_json::json;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ingest_derive_ask() {
    let dir = std::env::temp_dir().join(format!("folio-m4-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = Arc::new(Config::default());
    let graph = Graph::open(&dir.join("m.rl"), 384).unwrap();

    let extraction = json!({
        "entities": [{"name": "RES-PLAT", "type": "Reservation"}],
        "facts": [
            {"event": 1, "op": "assert", "subject": "RES-PLAT", "subject_type": "Reservation", "predicate": "has_room", "object": "101"},
            {"event": 1, "op": "assert", "subject": "RES-PLAT", "subject_type": "Reservation", "predicate": "has room", "object": "102"},
            {"event": 2, "op": "assert", "subject": "RES-PLAT", "subject_type": "Reservation", "predicate": "has_room", "object": "103"},
            {"event": 3, "op": "retract", "subject": "RES-PLAT", "predicate": "has_room", "object": "102"}
        ],
        "rules": [
            {"event": 0, "source_text": "3+ rooms get free breakfast", "spec": {"name": "rooms_booked", "kind": "count",
              "match": {"predicate": "has_room"}, "group_by": "subject", "key": "rooms_booked:{subject}"}},
            {"event": 0, "spec": {"name": "free_breakfast", "kind": "expr", "inputs": ["rooms_booked:{subject}"],
              "expr": "rooms_booked >= 3", "key": "free_breakfast:{subject}"}},
            {"event": 0, "spec": {"name": "evil", "kind": "expr", "inputs": ["x:{subject}"], "expr": "MATCH (n) DETACH DELETE n", "key": "evil:{subject}"}}
        ]
    });
    let mock = Arc::new(MockProvider::texts(&[
        &extraction.to_string(),
        "No — RES-PLAT has 2 rooms, so no free breakfast.",
    ]));
    let llm = Arc::new(Llm::single(mock.clone()));
    let mem = Memory::new(cfg, graph, Arc::new(HashEmbedder::new(384)), llm);

    let ev = |id: &str, t: &str, text: &str| EventIn {
        id: Some(id.into()),
        text: text.into(),
        occurred_at: Some(t.into()),
        source: None,
    };
    let rep = mem
        .ingest(
            "s1",
            vec![
                ev(
                    "e0",
                    "2026-05-04T09:30:00Z",
                    "Policy: 3 or more rooms get free breakfast.",
                ),
                ev(
                    "e1",
                    "2026-05-05T10:12:00Z",
                    "RES-PLAT created with rooms 101 and 102.",
                ),
                ev("e2", "2026-05-05T10:15:00Z", "Room 103 added to RES-PLAT."),
                ev(
                    "e3",
                    "2026-05-08T16:20:00Z",
                    "Cancelled room 102 on RES-PLAT.",
                ),
            ],
            &IngestOpts::default(),
        )
        .await
        .unwrap();
    println!("{}", serde_json::to_string_pretty(&rep).unwrap());
    assert_eq!(rep.rules_added, vec!["rooms_booked", "free_breakfast"]);
    assert_eq!(rep.rules_rejected.len(), 1, "unsafe expr rejected");
    assert_eq!(
        mem.derive.get("s1", "rooms_booked:RES-PLAT").unwrap(),
        Some(json!(2))
    );
    assert_eq!(
        mem.derive.get("s1", "free_breakfast:RES-PLAT").unwrap(),
        Some(json!(false))
    );

    let ans = mem
        .ask(
            "s1",
            "Does RES-PLAT get free breakfast?",
            &AskOpts::default(),
        )
        .await
        .unwrap();
    println!("{}", serde_json::to_string_pretty(&ans).unwrap());
    assert!(ans.answer.contains("No"));
    let seen = mock.seen.lock().unwrap();
    let prompt = &seen[1].messages[1].content;
    println!("--- answer prompt ---\n{prompt}");
    assert!(prompt.contains("free_breakfast:RES-PLAT = false"));
    assert!(prompt.contains("(superseded"));
    assert!(ans.gathered.iter().any(|g| g["tree"].is_object()));
}
