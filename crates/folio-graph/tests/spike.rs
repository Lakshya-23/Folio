//! M0 spike: prove the Relate features Folio depends on work from Rust against a single-file `.rl` store.

use std::collections::BTreeMap;
use std::sync::Arc;

use relate::{Database, Error, Value};

fn p(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

fn vec_val(v: &[f64]) -> Value {
    Value::List(
        v.iter()
            .map(|x| Value::Float(*x))
            .collect::<Vec<_>>()
            .into(),
    )
}

fn scratch_path() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("folio-spike-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("scratch.rl")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn relate_spike() {
    let path = scratch_path();
    let _ = std::fs::remove_file(&path);
    let path_s = path.to_string_lossy().to_string();

    {
        let db = Arc::new(Database::open(&path_s).expect("open .rl"));
        let mut c = db.connect().unwrap();

        // Schema: vector + full-text + lookup index.
        c.query(
            "CREATE VECTOR INDEX doc_vec FOR (d:Doc) ON (d.embedding) \
             OPTIONS {indexConfig: {`vector.dimensions`: 3, `vector.similarity_function`: 'cosine'}}",
        )
        .unwrap();
        c.query("CREATE FULLTEXT INDEX doc_ft FOR (d:Doc) ON EACH [d.title, d.text]")
            .unwrap();
        c.query("CREATE INDEX doc_id FOR (d:Doc) ON (d.id)")
            .unwrap();

        // Parameterized batch insert with UNWIND.
        let rows = [
            (
                "d1",
                "Venue guide",
                "The lakeside venue has twelve rooms",
                [1.0, 0.0, 0.0],
            ),
            (
                "d2",
                "Breakfast policy",
                "Groups with three rooms get free breakfast",
                [0.0, 1.0, 0.0],
            ),
            (
                "d3",
                "Catering quote",
                "Vegetarian menu quote from the caterer",
                [0.0, 0.0, 1.0],
            ),
        ];
        let rows_val = Value::List(
            rows.iter()
                .map(|(id, t, x, e)| {
                    Value::Map(Arc::new(
                        p(&[
                            ("id", Value::String((*id).into())),
                            ("title", Value::String((*t).into())),
                            ("text", Value::String((*x).into())),
                            ("embedding", vec_val(e)),
                        ])
                        .into(),
                    ))
                })
                .collect::<Vec<_>>()
                .into(),
        );
        c.query_with_params(
            "UNWIND $rows AS r CREATE (:Doc {id: r.id, title: r.title, text: r.text, embedding: r.embedding})",
            p(&[("rows", rows_val)]),
        )
        .unwrap();

        // Vector search via SEARCH clause.
        let r = c
            .query_with_params(
                "MATCH (d:Doc) SEARCH d IN (VECTOR INDEX doc_vec FOR $q LIMIT 1) SCORE AS s RETURN d.id AS id, s",
                p(&[("q", vec_val(&[0.1, 0.9, 0.0]))]),
            )
            .unwrap();
        println!("vector: {:?}", r.rows);
        assert_eq!(r.rows[0][0].as_string(), Some("d2"));

        // Vector search via procedure.
        let r = c
            .query_with_params(
                "CALL db.index.vector.queryNodes('doc_vec', 2, $q) YIELD node, score RETURN node.id, score",
                p(&[("q", vec_val(&[0.9, 0.1, 0.0]))]),
            )
            .unwrap();
        println!("vector proc: {:?}", r.rows);
        assert_eq!(r.rows[0][0].as_string(), Some("d1"));

        // Full-text search.
        let r = c
            .query_with_params(
                "CALL db.index.fulltext.queryNodes('doc_ft', $q) YIELD node, score RETURN node.id, score",
                p(&[("q", Value::String("breakfast".into()))]),
            )
            .unwrap();
        println!("fulltext: {:?}", r.rows);
        assert_eq!(r.rows[0][0].as_string(), Some("d2"));

        // Derived-fact chain + quantified path pattern over DERIVED_FROM.
        c.query(
            "CREATE (f:Fact {id:'f1'}), (a:Derived {key:'rooms'}), (b:Derived {key:'breakfast'}), \
             (a)-[:DERIVED_FROM]->(f), (b)-[:DERIVED_FROM]->(a)",
        )
        .unwrap();
        let r = c
            .query(
                "MATCH (f:Fact {id:'f1'})<-[:DERIVED_FROM]-+(d:Derived) RETURN d.key ORDER BY d.key",
            )
            .unwrap();
        println!("qpp: {:?}", r.rows);
        assert_eq!(r.rows.len(), 2);

        // MERGE is idempotent.
        for _ in 0..2 {
            c.query_with_params(
                "MERGE (e:Entity {id: $id}) ON CREATE SET e.name = $name",
                p(&[
                    ("id", Value::String("e1".into())),
                    ("name", Value::String("Team A".into())),
                ]),
            )
            .unwrap();
        }
        let r = c.query("MATCH (e:Entity) RETURN count(e)").unwrap();
        assert_eq!(r.rows[0][0], Value::Int(1));

        // Two concurrent tokio tasks writing in explicit transactions (sync API via spawn_blocking).
        let mut handles = Vec::new();
        for t in 0..2i64 {
            let db = db.clone();
            handles.push(tokio::task::spawn_blocking(move || {
                let mut conn = db.connect().unwrap();
                let mut done = 0;
                while done < 20 {
                    conn.begin().unwrap();
                    let res = conn
                        .query_with_params(
                            "CREATE (:Event {task: $t, n: $n})",
                            p(&[("t", Value::Int(t)), ("n", Value::Int(done))]),
                        )
                        .and_then(|_| conn.commit());
                    match res {
                        Ok(_) => done += 1,
                        Err(Error::Conflict) => {
                            let _ = conn.rollback();
                        }
                        Err(e) => panic!("write failed: {e:?}"),
                    }
                }
            }));
        }
        for h in handles {
            h.await.unwrap();
        }
        let r = c.query("MATCH (e:Event) RETURN count(e)").unwrap();
        assert_eq!(r.rows[0][0], Value::Int(40));

        db.checkpoint().unwrap();
    }

    // Reopen and read back.
    let db = Database::open(&path_s).expect("reopen");
    let mut c = db.connect().unwrap();
    let r = c
        .query("MATCH (n) UNWIND labels(n) AS l RETURN l, count(*) ORDER BY l")
        .unwrap();
    println!("after reopen: {:?}", r.rows);
    let r = c.query("MATCH (d:Doc) RETURN count(d)").unwrap();
    assert_eq!(r.rows[0][0], Value::Int(3));
    let r = c.query("SHOW INDEXES").unwrap();
    println!("indexes: {} rows", r.rows.len());
    assert!(r.rows.len() >= 3);

    let _ = std::fs::remove_file(&path);
}
