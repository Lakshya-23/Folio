//! M2 smoke: migrations, every node type round-trips, edges, hybrid search on a fixture.

use folio_graph::embed::{Embedder, HashEmbedder};
use folio_graph::{Exec, Graph, Label, Rel, SearchOpts, hybrid_search};
use serde_json::json;

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("folio-m2-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("g.rl")
}

#[test]
fn every_label_round_trips_and_migrations_are_idempotent() {
    let path = scratch("labels");
    {
        let g = Graph::open(&path, 384).unwrap();
        assert_eq!(g.migrations().unwrap(), vec![1]);
        let ses = g
            .auto()
            .create(Label::Session, json!({"title": "t"}))
            .unwrap();
        for &l in Label::ALL {
            if l == Label::Session {
                continue;
            }
            let id = g
                .auto()
                .create(l, json!({"session": ses, "text": format!("a {l}")}))
                .unwrap();
            let row = g.auto().get(l, &id).unwrap().expect("node");
            assert_eq!(row["id"], json!(id));
            assert_eq!(row["session"], json!(ses));
        }
        let n = g
            .query_sync(
                "MATCH (:Session {id: $s})<-[:IN_SESSION]-(n) RETURN count(n) AS c",
                json!({"s": ses}),
            )
            .unwrap();
        assert_eq!(n[0]["c"], json!(Label::ALL.len() as i64 - 1));

        // A transaction with several writes + an edge.
        let (f, d) = g
            .write_sync(|tx| {
                let f = tx.create(
                    Label::Fact,
                    json!({"subject": "r1", "predicate": "has_room"}),
                )?;
                let d = tx.create(Label::Derived, json!({"key": "rooms:r1"}))?;
                tx.link(
                    (Label::Derived, &d),
                    Rel::DerivedFrom,
                    (Label::Fact, &f),
                    json!(null),
                )?;
                Ok::<_, folio_graph::GraphError>((f, d))
            })
            .unwrap();
        let r = g
            .query_sync(
                "MATCH (d:Derived {id: $d})-[:DERIVED_FROM]->(f:Fact) RETURN f.id AS f",
                json!({"d": d}),
            )
            .unwrap();
        assert_eq!(r[0]["f"], json!(f));
        g.checkpoint().unwrap();
    }
    // Reopen: migrations not re-applied.
    let g = Graph::open(&path, 384).unwrap();
    assert_eq!(g.migrations().unwrap(), vec![1]);
}

#[test]
fn hybrid_search_finds_fixture_docs() {
    let path = scratch("search");
    let g = Graph::open(&path, 384).unwrap();
    let e = HashEmbedder::new(384);
    let docs = [
        (
            "s1",
            "The lakeside venue has twelve rooms and a conference hall",
        ),
        (
            "s1",
            "Groups that book three or more rooms get free breakfast",
        ),
        (
            "s1",
            "The caterer quoted a vegetarian menu for forty guests",
        ),
        ("s2", "Free breakfast is never offered at the airport hotel"),
    ];
    for (s, t) in docs {
        let v = e.embed_one(t).unwrap();
        g.auto()
            .create(Label::Doc, json!({"session": s, "text": t, "embedding": v}))
            .unwrap();
    }
    let q = "who gets free breakfast with rooms";
    let qv = e.embed_one(q).unwrap();
    let hits = hybrid_search(&g, q, &qv, &SearchOpts::new(&[Label::Doc], 3).session("s1")).unwrap();
    println!("{hits:#?}");
    assert!(hits[0].text.contains("free breakfast"));
    assert!(
        hits.iter().all(|h| !h.text.contains("airport")),
        "session filter"
    );
    assert!(hits[0].vector_score.is_some() && hits[0].fulltext_score.is_some());
}

/// Real BGE-small (downloads the model once into `.folio/models`). `cargo test -- --ignored`.
#[test]
#[ignore]
fn bge_small_semantic_search() {
    let cache = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.folio/models");
    let e = folio_graph::embed::FastEmbedder::bge_small(&cache).unwrap();
    let path = scratch("bge");
    let g = Graph::open(&path, 384).unwrap();
    for t in [
        "Reservation R7 cancelled one of its rooms",
        "The caterer quoted a vegetarian menu",
        "Quarterly revenue grew eight percent",
    ] {
        let v = e.embed_one(t).unwrap();
        assert_eq!(v.len(), 384);
        g.auto()
            .create(Label::Fact, json!({"text": t, "embedding": v}))
            .unwrap();
    }
    let q = "a booking was called off";
    let hits = hybrid_search(
        &g,
        q,
        &e.embed_one(q).unwrap(),
        &SearchOpts::new(&[Label::Fact], 3),
    )
    .unwrap();
    println!("{hits:#?}");
    assert!(hits[0].text.contains("cancelled"));
}
