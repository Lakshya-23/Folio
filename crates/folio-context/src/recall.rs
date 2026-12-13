//! Recall (SPEC §9.3): the agent's `recall(query, k)` tool — hybrid search over filed
//! knowledge plus a one-hop expansion — and proactive recall of filed nodes that share
//! entities with what was just learned.

use std::collections::BTreeSet;

use folio_graph::{Graph, Label, SearchOpts, SharedEmbedder, hybrid_search};
use serde::Serialize;
use serde_json::json;

use crate::Result;
use crate::compiler::Item;

pub type RecallItem = Item;

pub struct Recall {
    graph: Graph,
    embedder: SharedEmbedder,
    rrf_k: f64,
}

const RECALL_LABELS: &[Label] = &[
    Label::Fact,
    Label::Derived,
    Label::Claim,
    Label::Artifact,
    Label::Doc,
];

#[derive(Debug, Clone, Serialize, Default)]
pub struct RecallStats {
    pub hits: i64,
    pub lost: i64,
}

impl Recall {
    pub fn new(graph: Graph, embedder: SharedEmbedder, rrf_k: f64) -> Self {
        Self {
            graph,
            embedder,
            rrf_k,
        }
    }

    /// Hybrid search + 1-hop context. Records `RECALLED` edges from `turn_id` and updates the
    /// session's `recall_hits` (something found) / `recall_lost` (nothing found) counters.
    pub fn recall(
        &self,
        session: &str,
        query: &str,
        k: usize,
        turn_id: Option<&str>,
    ) -> Result<Vec<Item>> {
        let span = tracing::info_span!(
            "folio.recall",
            session,
            query,
            k,
            found = tracing::field::Empty
        );
        let _g = span.enter();
        let qv = self.embedder.embed_one(query)?;
        let mut opts = SearchOpts::new(RECALL_LABELS, k).session(session);
        opts.rrf_k = self.rrf_k;
        let hits = hybrid_search(&self.graph, query, &qv, &opts)?;
        let mut out = Vec::new();
        for h in &hits {
            let l = h.label;
            let rows = self.graph.query_sync(
                &format!(
                    "MATCH (n:{l} {{id: $id}}) OPTIONAL MATCH (n)-[r]-(m) \
                     WHERE type(r) IN ['ABOUT', 'MENTIONS', 'SUPPORTED_BY', 'ANSWERS', 'RESULT_OF', 'SUPERSEDES'] \
                     RETURN n.summary AS summary, n.active AS active, \
                     collect(DISTINCT type(r) + ' ' + coalesce(m.name, m.id))[..3] AS near"
                ),
                json!({"id": h.id}),
            )?;
            let r = rows.first();
            let mut text = match (l, r.and_then(|r| r["summary"].as_str())) {
                (Label::Artifact, Some(sm)) => format!("Artifact: {sm}"),
                _ => format!("{l}: {}", h.text),
            };
            if l == Label::Fact && r.and_then(|r| r["active"].as_bool()) == Some(false) {
                text.push_str(" (superseded)");
            }
            if let Some(near) = r
                .and_then(|r| r["near"].as_array())
                .filter(|a| !a.is_empty())
            {
                let near: Vec<&str> = near.iter().filter_map(|v| v.as_str()).collect();
                text.push_str(&format!(" (→ {})", near.join("; ")));
            }
            out.push(Item {
                id: h.id.clone(),
                label: l.to_string(),
                text,
                score: h.score,
                reason: format!("recall: {query}"),
            });
        }
        span.record("found", out.len());
        let found = !out.is_empty();
        self.graph.query_sync(
            "MATCH (s:Session {id: $s}) SET s.recall_hits = coalesce(s.recall_hits, 0) + $h, \
             s.recall_lost = coalesce(s.recall_lost, 0) + $l",
            json!({"s": session, "h": found as i64, "l": (!found) as i64}),
        )?;
        if let Some(t) = turn_id {
            let rows: Vec<_> = out
                .iter()
                .map(|i| json!({"id": i.id, "label": i.label, "score": i.score}))
                .collect();
            for l in RECALL_LABELS {
                let these: Vec<_> = rows
                    .iter()
                    .filter(|r| r["label"] == json!(l.as_str()))
                    .cloned()
                    .collect();
                if these.is_empty() {
                    continue;
                }
                self.graph.query_sync(
                    &format!(
                        "MATCH (t:Turn {{id: $t}}) UNWIND $rows AS r MATCH (n:{l} {{id: r.id}}) \
                         CREATE (t)-[:RECALLED {{query: $q, score: r.score}}]->(n)"
                    ),
                    json!({"t": t, "rows": these, "q": query}),
                )?;
            }
        }
        Ok(out)
    }

    /// Filed nodes sharing entities with `new_ids` that are not in the working set.
    pub fn proactive(
        &self,
        session: &str,
        new_ids: &[String],
        working_set: &BTreeSet<String>,
        k: usize,
    ) -> Result<Vec<Item>> {
        if new_ids.is_empty() || k == 0 {
            return Ok(vec![]);
        }
        let span = tracing::info_span!(
            "folio.recall.proactive",
            session,
            new = new_ids.len(),
            found = tracing::field::Empty
        );
        let _g = span.enter();
        let exclude: Vec<&String> = working_set.iter().chain(new_ids).collect();
        let rows = self.graph.query_sync(
            "MATCH (n) WHERE n.id IN $ids AND n.session = $s \
             MATCH (n)-[:ABOUT|MENTIONS]-(e:Entity)-[:ABOUT|MENTIONS]-(m) \
             WHERE m.session = $s AND NOT m.id IN $ex AND (m:Fact OR m:Claim OR m:Artifact) \
             AND coalesce(m.active, true) = true \
             RETURN m.id AS id, labels(m)[0] AS label, coalesce(m.summary, m.text) AS text, \
             count(DISTINCT e) AS shared, collect(DISTINCT e.name)[..3] AS via \
             ORDER BY shared DESC, id LIMIT $k",
            json!({"ids": new_ids, "s": session, "ex": exclude, "k": k as i64}),
        )?;
        let out: Vec<Item> = rows
            .iter()
            .map(|r| Item {
                id: r["id"].as_str().unwrap_or_default().into(),
                label: r["label"].as_str().unwrap_or_default().into(),
                text: format!(
                    "{}: {}",
                    r["label"].as_str().unwrap_or(""),
                    r["text"].as_str().unwrap_or("")
                ),
                score: r["shared"].as_f64().unwrap_or(1.0),
                reason: format!("shares entities {}", r["via"]),
            })
            .collect();
        span.record("found", out.len());
        Ok(out)
    }

    pub fn stats(&self, session: &str) -> Result<RecallStats> {
        let rows = self.graph.query_sync(
            "MATCH (s:Session {id: $s}) RETURN s.recall_hits AS h, s.recall_lost AS l",
            json!({"s": session}),
        )?;
        Ok(rows
            .first()
            .map(|r| RecallStats {
                hits: r["h"].as_i64().unwrap_or(0),
                lost: r["l"].as_i64().unwrap_or(0),
            })
            .unwrap_or_default())
    }
}
