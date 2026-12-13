//! Session export (`folio export`, `GET /v1/sessions/{id}/export`) and subgraph JSON for the viewer.

use folio_derive::Derive;
use folio_graph::{Graph, Result};
use serde_json::{Map, Value as Json, json};

const MAX_TEXT: usize = 4000;

fn trim_props(mut o: Map<String, Json>) -> Map<String, Json> {
    for k in ["text", "messages_json", "spec_json"] {
        if let Some(Json::String(s)) = o.get_mut(k)
            && s.chars().count() > MAX_TEXT
        {
            *s = s.chars().take(MAX_TEXT).collect::<String>() + " …";
        }
    }
    o
}

/// Nodes of a session (optionally only some labels) and the edges among them.
pub fn graph_json(
    g: &Graph,
    session: &str,
    labels: Option<&[String]>,
    limit: usize,
) -> Result<Json> {
    let rows = g.query_sync(
        "MATCH (n {session: $s}) WHERE $labels IS NULL OR labels(n)[0] IN $labels \
         RETURN n AS n ORDER BY n.created_at, n.id LIMIT $lim",
        json!({"s": session, "labels": labels, "lim": limit as i64}),
    )?;
    let mut ids = Vec::new();
    let nodes: Vec<Json> = rows
        .into_iter()
        .filter_map(|mut r| match r.remove("n") {
            Some(Json::Object(mut o)) => {
                let label = o
                    .remove("_labels")
                    .and_then(|l| l.as_array()?.first().cloned())
                    .unwrap_or(Json::Null);
                let id = o.get("id").cloned().unwrap_or(Json::Null);
                ids.push(id.clone());
                Some(json!({"id": id, "label": label, "props": trim_props(o)}))
            }
            _ => None,
        })
        .collect();
    let edges = g.query_sync(
        "MATCH (a {session: $s})-[r]->(b {session: $s}) WHERE a.id IN $ids AND b.id IN $ids \
         RETURN a.id AS source, b.id AS target, type(r) AS type, properties(r) AS props",
        json!({"s": session, "ids": ids}),
    )?;
    Ok(json!({"nodes": nodes, "edges": edges}))
}

/// Everything the replay viewer needs for one session, as one JSON document.
pub fn export_session(g: &Graph, d: &Derive, session: &str) -> Result<Json> {
    let p = json!({"s": session});
    let ses = g.query_sync("MATCH (s:Session {id: $s}) RETURN s AS s", p.clone())?;
    let turns = g.query_sync(
        "MATCH (t:Turn {session: $s}) RETURN t.id AS id, t.index AS index, t.model AS model, t.tokens_in AS tokens_in, \
         t.tokens_out AS tokens_out, t.context_tokens AS context_tokens, t.text AS text, t.messages_json AS messages \
         ORDER BY index",
        p.clone(),
    )?;
    let turns: Vec<Json> = turns
        .into_iter()
        .map(|mut t| {
            let msgs = t.remove("messages").and_then(|m| {
                m.as_str()
                    .and_then(|s| serde_json::from_str::<Json>(s).ok())
            });
            t.insert("messages".into(), msgs.unwrap_or(Json::Null));
            Json::Object(t)
        })
        .collect();
    let snaps = g.query_sync(
        "MATCH (c:ContextSnapshot {session: $s}) OPTIONAL MATCH (c)-[i:INCLUDED]->(n) \
         WITH c, collect({id: n.id, label: labels(n)[0], section: i.section, rank: i.rank, tokens: i.tokens, \
         reason: i.reason, score: i.score}) AS included \
         RETURN c.id AS id, c.turn_index AS turn_index, c.budget AS budget, c.tokens_used AS tokens_used, \
         c.sections_json AS sections, included ORDER BY turn_index, id",
        p.clone(),
    )?;
    let snaps: Vec<Json> = snaps
        .into_iter()
        .map(|mut s| {
            let sec = s.remove("sections").and_then(|m| {
                m.as_str()
                    .and_then(|x| serde_json::from_str::<Json>(x).ok())
            });
            s.insert("sections".into(), sec.unwrap_or(Json::Null));
            Json::Object(s)
        })
        .collect();
    let derived: Vec<Json> = d
        .list(session)
        .map_err(|e| folio_graph::GraphError::Invalid(e.to_string()))?
        .into_iter()
        .map(|x| {
            let key = x["key"].as_str().unwrap_or_default().to_string();
            let tree = d.explain(session, &key).ok().flatten();
            json!({"key": key, "value": x["value"], "stale": x["stale"], "version": x["version"], "tree": tree})
        })
        .collect();
    let runs = g.query_sync(
        "MATCH (r:Run {session: $s}) RETURN r.id AS id, r.started_at AS started_at, r.ended_at AS ended_at, \
         r.metrics_json AS metrics ORDER BY started_at",
        p,
    )?;
    Ok(json!({
        "schema": "folio-export/v1",
        "exported_at": folio_core::now_rfc3339(),
        "session": ses.into_iter().next().map(|mut r| r.remove("s").unwrap_or(Json::Null)).unwrap_or(Json::Null),
        "graph": graph_json(g, session, None, 5000)?,
        "turns": turns,
        "snapshots": snaps,
        "derived": derived,
        "runs": runs,
    }))
}

/// Copy one session's subgraph (its nodes, embeddings included, the Session node and the edges
/// among them) into a new single-file store at `dest`. The live store stays open for writing;
/// Relate cannot clone a writer-held file, so this copies through Cypher instead.
pub fn export_rl(g: &Graph, session: &str, dest: &std::path::Path, dims: usize) -> Result<usize> {
    if dest.exists() {
        std::fs::remove_file(dest).map_err(|e| folio_graph::GraphError::Io(e.to_string()))?;
    }
    let out = Graph::open(dest, dims)?;
    let n = copy_session(g, &out, session)?;
    out.checkpoint()?;
    drop(out);
    Ok(n)
}

/// Copy one session's nodes (properties, embeddings included) and the relationships between them from `g`
/// into `out`. The session must not exist in `out` yet.
pub fn copy_session(g: &Graph, out: &Graph, session: &str) -> Result<usize> {
    use folio_graph::{Label, Rel};
    let p = json!({"s": session});
    let nodes = g.query_sync(
        "MATCH (n) WHERE n.session = $s OR (n:Session AND n.id = $s) \
         RETURN labels(n)[0] AS label, properties(n) AS props",
        p.clone(),
    )?;
    let mut by_label: std::collections::BTreeMap<String, Vec<Json>> = Default::default();
    for r in &nodes {
        if let Some(l) = r["label"].as_str() {
            by_label
                .entry(l.to_string())
                .or_default()
                .push(r["props"].clone());
        }
    }
    let mut n = 0;
    for (label, rows) in by_label {
        let Some(l) = Label::parse(&label) else {
            continue;
        };
        for chunk in rows.chunks(200) {
            out.query_sync(
                &format!("UNWIND $rows AS r CREATE (n:{l}) SET n = r"),
                json!({"rows": chunk}),
            )?;
            n += chunk.len();
        }
    }
    let edges = g.query_sync(
        "MATCH (a)-[r]->(b) WHERE (a.session = $s OR (a:Session AND a.id = $s)) \
         AND (b.session = $s OR (b:Session AND b.id = $s)) \
         RETURN labels(a)[0] AS la, a.id AS a, type(r) AS t, labels(b)[0] AS lb, b.id AS b, properties(r) AS p",
        p,
    )?;
    let mut by_type: std::collections::BTreeMap<(String, String, String), Vec<Json>> =
        Default::default();
    for e in &edges {
        let (Some(la), Some(t), Some(lb)) = (e["la"].as_str(), e["t"].as_str(), e["lb"].as_str())
        else {
            continue;
        };
        by_type
            .entry((la.into(), t.into(), lb.into()))
            .or_default()
            .push(json!({"a": e["a"], "b": e["b"], "p": e["p"]}));
    }
    for ((la, t, lb), rows) in by_type {
        let (Some(la), Some(t), Some(lb)) = (Label::parse(&la), Rel::parse(&t), Label::parse(&lb))
        else {
            continue;
        };
        for chunk in rows.chunks(500) {
            out.query_sync(
                &format!(
                    "UNWIND $rows AS r MATCH (a:{la} {{id: r.a}}) MATCH (b:{lb} {{id: r.b}}) \
                     CREATE (a)-[x:{t}]->(b) SET x = r.p"
                ),
                json!({"rows": chunk}),
            )?;
        }
    }
    Ok(n)
}
