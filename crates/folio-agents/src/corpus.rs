//! Load a directory of markdown/text documents into a session as `Doc` nodes.

use std::path::Path;

use folio_graph::{Graph, SharedEmbedder};
use serde_json::json;

use crate::Result;

/// Load every `*.md` / `*.txt` file in `dir` (sorted). Doc ids are `doc_<file stem>` scoped to
/// the session; re-loading is idempotent. Returns the number of docs.
pub fn load(graph: &Graph, embedder: &SharedEmbedder, session: &str, dir: &Path) -> Result<usize> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| folio_graph::GraphError::Io(format!("{}: {e}", dir.display())))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "md" || x == "txt"))
        .collect();
    files.sort();
    let mut n = 0;
    for p in files {
        let text =
            std::fs::read_to_string(&p).map_err(|e| folio_graph::GraphError::Io(e.to_string()))?;
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("doc");
        let title = text
            .lines()
            .find(|l| !l.trim().is_empty())
            .map(|l| l.trim_start_matches('#').trim().to_string())
            .unwrap_or_else(|| stem.to_string());
        let head: String = text.chars().take(2000).collect();
        let v = embedder.embed_one(&format!("{title}\n{head}"))?;
        graph.query_sync(
            "MERGE (d:Doc {id: $id}) ON CREATE SET d.session = $s, d.title = $title, d.text = $text, \
             d.embedding = $v, d.uri = $uri, d.created_at = $t \
             WITH d MATCH (ss:Session {id: $s}) MERGE (d)-[:IN_SESSION]->(ss)",
            json!({"id": format!("doc_{}_{stem}", session), "s": session, "title": title, "text": text,
                   "v": v, "uri": p.display().to_string(), "t": folio_core::now_rfc3339()}),
        )?;
        n += 1;
    }
    Ok(n)
}
