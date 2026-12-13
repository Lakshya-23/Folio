//! Hybrid search: vector (Relate vector index, session-filtered) + full-text (Relate full-text
//! index), fused with reciprocal rank fusion.

use std::collections::HashMap;

use serde::Serialize;
use serde_json::{Value as Json, json};

use crate::Result;
use crate::embed::tokens;
use crate::schema::Label;
use crate::store::Graph;

#[derive(Debug, Clone)]
pub struct SearchOpts {
    pub labels: Vec<Label>,
    pub k: usize,
    pub rrf_k: f64,
    /// Restrict to nodes whose `session` property equals this.
    pub session: Option<String>,
}

impl SearchOpts {
    pub fn new(labels: &[Label], k: usize) -> Self {
        Self {
            labels: labels.to_vec(),
            k,
            rrf_k: 60.0,
            session: None,
        }
    }
    pub fn session(mut self, s: impl Into<String>) -> Self {
        self.session = Some(s.into());
        self
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub id: String,
    pub label: Label,
    pub text: String,
    /// Fused RRF score.
    pub score: f64,
    /// Relate cosine score in [0,1] (0.5 = orthogonal), if it came from the vector side.
    pub vector_score: Option<f64>,
    pub fulltext_score: Option<f64>,
}

/// Full-text query from free text: alphanumeric tokens only (no Lucene operators leak in).
pub fn fulltext_query(text: &str) -> String {
    let mut seen = Vec::new();
    for t in tokens(text) {
        if t.len() > 1 && !seen.contains(&t) {
            seen.push(t);
        }
    }
    seen.join(" ")
}

fn ranked(rows: Vec<crate::store::Row>) -> Vec<(String, String, f64)> {
    rows.into_iter()
        .filter_map(|r| {
            Some((
                r.get("id")?.as_str()?.to_string(),
                r.get("text")
                    .and_then(Json::as_str)
                    .unwrap_or("")
                    .to_string(),
                r.get("score")?.as_f64()?,
            ))
        })
        .collect()
}

/// Vector top-k for one label.
pub fn vector_search(
    g: &Graph,
    label: Label,
    vec: &[f32],
    k: usize,
    session: Option<&str>,
) -> Result<Vec<(String, String, f64)>> {
    if vec.iter().all(|x| *x == 0.0) {
        return Ok(vec![]);
    }
    let idx = label.vector_index();
    let filter = if session.is_some() {
        "WHERE n.session = $s "
    } else {
        ""
    };
    let cypher = format!(
        "MATCH (n:{label}) SEARCH n IN (VECTOR INDEX {idx} FOR $q {filter}LIMIT $k) SCORE AS score \
         RETURN n.id AS id, n.text AS text, score ORDER BY score DESC"
    );
    let mut p = json!({"q": vec, "k": k as i64});
    if let Some(s) = session {
        p["s"] = json!(s);
    }
    Ok(ranked(g.query_sync(&cypher, p)?))
}

/// Full-text top-k for one label (over-fetches, then filters by session).
pub fn fulltext_search(
    g: &Graph,
    label: Label,
    text: &str,
    k: usize,
    session: Option<&str>,
) -> Result<Vec<(String, String, f64)>> {
    let q = fulltext_query(text);
    if q.is_empty() {
        return Ok(vec![]);
    }
    let idx = label.fulltext_index();
    let fetch = if session.is_some() { k * 8 } else { k };
    let filter = if session.is_some() {
        "WHERE n.session = $s "
    } else {
        ""
    };
    let cypher = format!(
        "MATCH (n:{label}) SEARCH n IN (FULLTEXT INDEX {idx} FOR $q LIMIT $f) SCORE AS score {filter}\
         RETURN n.id AS id, n.text AS text, score ORDER BY score DESC LIMIT $k"
    );
    let mut p = json!({"q": q, "f": fetch as i64, "k": k as i64});
    if let Some(s) = session {
        p["s"] = json!(s);
    }
    Ok(ranked(g.query_sync(&cypher, p)?))
}

/// Hybrid search across labels. `query_vec` should come from the same embedder as the store.
pub fn hybrid_search(
    g: &Graph,
    query_text: &str,
    query_vec: &[f32],
    opts: &SearchOpts,
) -> Result<Vec<Hit>> {
    let mut hits: HashMap<String, Hit> = HashMap::new();
    let session = opts.session.as_deref();
    for &label in &opts.labels {
        if !label.is_searchable() {
            continue;
        }
        let vec_hits = vector_search(g, label, query_vec, opts.k, session)?;
        let ft_hits = fulltext_search(g, label, query_text, opts.k, session)?;
        for (side, list) in [(0, vec_hits), (1, ft_hits)] {
            for (rank, (id, text, score)) in list.into_iter().enumerate() {
                let h = hits.entry(id.clone()).or_insert_with(|| Hit {
                    id,
                    label,
                    text,
                    score: 0.0,
                    vector_score: None,
                    fulltext_score: None,
                });
                h.score += 1.0 / (opts.rrf_k + rank as f64 + 1.0);
                if side == 0 {
                    h.vector_score = Some(score);
                } else {
                    h.fulltext_score = Some(score);
                }
            }
        }
    }
    let mut out: Vec<Hit> = hits.into_values().collect();
    out.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
    out.truncate(opts.k);
    Ok(out)
}
