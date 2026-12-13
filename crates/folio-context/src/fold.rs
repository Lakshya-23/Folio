//! Content-aware folding (SPEC §9.2): large outputs are filed as `Artifact`s and only a handle
//! (+ summary) stays inline; finished subgoals collapse into one result artifact; useless paths
//! become `DeadEnd`s.

use folio_core::est_tokens;
use folio_graph::{Exec, Graph, Label, Rel, SharedEmbedder};
use serde::Serialize;
use serde_json::json;

use crate::Result;

#[derive(Debug, Clone, Serialize)]
pub struct Folded {
    /// What goes into the conversation instead of the full text.
    pub inline: String,
    pub artifact_id: Option<String>,
    pub tokens_before: usize,
    pub tokens_after: usize,
}

pub struct Folder {
    graph: Graph,
    embedder: SharedEmbedder,
    max_inline_tokens: usize,
}

/// Head-of-text summary (no model call): first lines up to ~`chars`.
pub fn head_summary(text: &str, chars: usize) -> String {
    let mut out = String::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if out.len() + line.len() > chars {
            if out.is_empty() {
                out = line.chars().take(chars).collect();
            }
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(line);
    }
    if out.len() < text.trim().len() {
        out.push_str(" …");
    }
    out
}

impl Folder {
    pub fn new(graph: Graph, embedder: SharedEmbedder, max_inline_tokens: usize) -> Self {
        Self {
            graph,
            embedder,
            max_inline_tokens,
        }
    }

    /// File `text` as an Artifact if it is over the inline limit. `summary` may carry the
    /// extractor's findings; otherwise a head-of-text summary is used.
    pub fn maybe_fold(
        &self,
        session: &str,
        turn_id: Option<&str>,
        kind: &str,
        title: &str,
        text: &str,
        summary: Option<&str>,
    ) -> Result<Folded> {
        let before = est_tokens(text);
        if before <= self.max_inline_tokens {
            return Ok(Folded {
                inline: text.to_string(),
                artifact_id: None,
                tokens_before: before,
                tokens_after: before,
            });
        }
        let span = tracing::info_span!(
            "folio.fold.offload",
            session,
            kind,
            tokens_before = before,
            tokens_after = tracing::field::Empty
        );
        let _g = span.enter();
        let summary = summary
            .map(String::from)
            .unwrap_or_else(|| head_summary(text, 600));
        let id = self.file(session, turn_id, kind, title, text, &summary)?;
        let inline = format!(
            "[filed as artifact {id}: {title} — {before} tokens. Summary: {summary}\nUse recall(query) to retrieve details from it.]"
        );
        let after = est_tokens(&inline);
        span.record("tokens_after", after);
        tracing::info!(
            gen_ai.operation.name = "gen_ai.conversation.compacted",
            tokens_before = before,
            tokens_after = after,
            artifact = %id,
            "gen_ai.conversation.compacted"
        );
        Ok(Folded {
            inline,
            artifact_id: Some(id),
            tokens_before: before,
            tokens_after: after,
        })
    }

    fn file(
        &self,
        session: &str,
        turn_id: Option<&str>,
        kind: &str,
        title: &str,
        text: &str,
        summary: &str,
    ) -> Result<String> {
        let head: String = text.chars().take(2000).collect();
        let v = self
            .embedder
            .embed_one(&format!("{title}\n{summary}\n{head}"))?;
        let hash = format!("{:x}", fnv(text));
        let ents = self.graph.query_sync(
            "MATCH (e:Entity {session: $s}) RETURN e.id AS id, e.name AS n",
            json!({"s": session}),
        )?;
        let lower = text.to_lowercase();
        let mentioned: Vec<String> = ents
            .iter()
            .filter(|r| {
                r["n"]
                    .as_str()
                    .is_some_and(|n| n.len() > 2 && lower.contains(&n.to_lowercase()))
            })
            .filter_map(|r| r["id"].as_str().map(String::from))
            .collect();
        self.graph.write_sync(|tx| {
            let id = tx.create(
                Label::Artifact,
                json!({
                    "session": session, "kind": kind, "title": title, "text": text, "summary": summary,
                    "tokens": est_tokens(text), "content_hash": hash, "embedding": v,
                }),
            )?;
            if let Some(t) = turn_id {
                tx.link((Label::Artifact, &id), Rel::FiledFrom, (Label::Turn, t), json!(null))?;
            }
            for e in &mentioned {
                tx.merge_link((Label::Artifact, &id), Rel::Mentions, (Label::Entity, e), json!(null))?;
            }
            Ok::<_, folio_graph::GraphError>(id)
        })
    }

    /// Collapse a finished subgoal: its transcript becomes one Artifact (`RESULT_OF`), the
    /// subgoal is marked done with its result summary.
    pub fn collapse_subgoal(
        &self,
        session: &str,
        subgoal_id: &str,
        summary: &str,
        transcript: &str,
    ) -> Result<String> {
        let span = tracing::info_span!(
            "folio.fold.offload",
            session,
            kind = "subgoal",
            tokens_before = est_tokens(transcript)
        );
        let _g = span.enter();
        let id = self.file(
            session,
            None,
            "subgoal_result",
            &format!("Result of {subgoal_id}"),
            transcript,
            summary,
        )?;
        self.graph.write_sync(|tx| {
            tx.link(
                (Label::Artifact, &id),
                Rel::ResultOf,
                (Label::Subgoal, subgoal_id),
                json!(null),
            )?;
            tx.set(
                Label::Subgoal,
                subgoal_id,
                json!({"status": "done", "result_summary": summary}),
            )?;
            Ok::<_, folio_graph::GraphError>(())
        })?;
        Ok(id)
    }

    /// Record a useless path so it is not revisited.
    pub fn mark_dead_end(
        &self,
        session: &str,
        target: (Label, &str),
        reason: &str,
    ) -> Result<String> {
        self.graph.write_sync(|tx| {
            let id = tx.create(
                Label::DeadEnd,
                json!({"session": session, "reason": reason, "target": target.1}),
            )?;
            tx.link((Label::DeadEnd, &id), Rel::Marked, target, json!(null))?;
            Ok::<_, folio_graph::GraphError>(id)
        })
    }
}

fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}
