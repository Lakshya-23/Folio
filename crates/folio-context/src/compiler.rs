//! The context compiler (SPEC §9.1). Every turn it builds the prompt from the graph:
//! fixed system text, then sections in priority order — pinned goal/plan, active-subgoal
//! neighbourhood, derived values, frontier, recalled items — each greedily packed by
//! score-per-token under its cap, then the most recent turns verbatim with what is left.
//! Everything packed is recorded as `(:ContextSnapshot)-[:INCLUDED {rank, tokens, section, reason}]->(n)`.

use std::collections::BTreeMap;

use folio_core::config::{Context as CtxConfig, Weights};
use folio_core::est_tokens;
use folio_graph::{Exec, Graph, Label, Rel, SharedEmbedder};
use folio_llm::{Message, MsgRole};
use serde::Serialize;
use serde_json::{Value as Json, json};

use crate::{Result, relevance};

/// Stands in for the opening user message when the recent-turns window no longer reaches it.
const RESUME_NOTE: &str =
    "Continue the task. Earlier turns are filed in the graph; the goal and plan are in the working set.";

/// A candidate or an already-chosen item (recalled / proactive hint).
#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub id: String,
    pub label: String,
    pub text: String,
    pub score: f64,
    pub reason: String,
}

#[derive(Debug, Clone, Default)]
pub struct CompileInput {
    pub session: String,
    pub turn_index: i64,
    /// Turn node this context is for (`SNAPSHOT_OF`).
    pub turn_id: Option<String>,
    /// System + tool instructions (always included).
    pub system: String,
    pub goal_id: Option<String>,
    pub active_subgoal: Option<String>,
    /// Text that defines relevance this turn (goal + active subgoal + last message).
    pub focus: String,
    /// The agent conversation so far (no system message); the tail is kept verbatim.
    pub recent: Vec<Message>,
    /// This turn's `recall` results.
    pub recalled: Vec<Item>,
    /// Proactive-recall hints ("you saw related information earlier").
    pub hints: Vec<Item>,
    /// Give-up frontier block, if the detector fired.
    pub frontier: Option<String>,
    /// Rolling summary of older turns (`compile_summary` strategy), rendered before the recent
    /// turns and counted against the recent-turns cap.
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Included {
    pub id: String,
    pub label: String,
    pub section: String,
    pub rank: usize,
    pub tokens: usize,
    pub score: f64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Compiled {
    #[serde(skip)]
    pub messages: Vec<Message>,
    pub snapshot_id: String,
    pub budget: usize,
    pub tokens_used: usize,
    pub section_tokens: BTreeMap<String, usize>,
    pub included: Vec<Included>,
    /// Recent messages kept verbatim / dropped (already filed in the graph).
    pub recent_kept: usize,
    pub recent_dropped: usize,
}

pub struct Compiler {
    graph: Graph,
    embedder: SharedEmbedder,
    cfg: CtxConfig,
}

fn type_weight(label: &str) -> f64 {
    match label {
        "Claim" => 1.0,
        "Derived" => 0.9,
        "Question" => 0.8,
        "Fact" => 0.7,
        "Artifact" => 0.6,
        "Doc" => 0.5,
        "Entity" => 0.4,
        _ => 0.3,
    }
}

struct Cand {
    id: String,
    label: String,
    text: String,
    sim: Option<f64>,
    graph: f64,
    created_at: String,
    reason: String,
}

fn score(w: &Weights, c: &Cand, recency: f64) -> f64 {
    w.rel * relevance(c.sim)
        + w.graph * c.graph
        + w.recency * recency
        + w.type_ * type_weight(&c.label)
}

/// Greedy pack by score/token under `cap`; returns chosen (in score order) and tokens used.
fn pack(w: &Weights, mut cands: Vec<Cand>, cap: usize) -> (Vec<Item>, usize) {
    // Recency: rank by created_at, newest first.
    cands.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    let mut scored: Vec<(Item, usize)> = cands
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let recency = 1.0 / (1.0 + i as f64 * 0.15);
            let s = score(w, &c, recency);
            let t = est_tokens(&c.text) + 4;
            (
                Item {
                    id: c.id,
                    label: c.label,
                    text: c.text,
                    score: s,
                    reason: c.reason,
                },
                t,
            )
        })
        .collect();
    scored.sort_by(|a, b| (b.0.score / b.1 as f64).total_cmp(&(a.0.score / a.1 as f64)));
    let mut used = 0;
    let mut out = Vec::new();
    for (it, t) in scored {
        if used + t <= cap {
            used += t;
            out.push(it);
        }
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    (out, used)
}

fn s(v: &Json) -> String {
    v.as_str().unwrap_or_default().to_string()
}

impl Compiler {
    pub fn new(graph: Graph, embedder: SharedEmbedder, cfg: CtxConfig) -> Self {
        Self {
            graph,
            embedder,
            cfg,
        }
    }

    pub fn compile(&self, input: &CompileInput) -> Result<Compiled> {
        let span = tracing::info_span!(
            "folio.context.compile",
            session = %input.session,
            turn = input.turn_index,
            budget = self.cfg.budget_tokens,
            tokens_used = tracing::field::Empty,
            items = tracing::field::Empty
        );
        let _g = span.enter();
        let budget = self.cfg.budget_tokens;
        let w = &self.cfg.weights;
        let cap = |f: f64| (budget as f64 * f) as usize;
        let qv = self.embedder.embed_one(&input.focus)?;
        let sess = &input.session;

        let mut sections: Vec<(&str, Vec<Item>, usize)> = Vec::new();
        let mut used = est_tokens(&input.system);

        // 1. Pinned: goal + plan tree.
        if let Some(goal) = &input.goal_id {
            let rows = self.graph.query_sync(
                "MATCH (g:Goal {id: $g}) OPTIONAL MATCH (g)-[:DECOMPOSES*1..3]->(s:Subgoal) \
                 RETURN g.text AS goal, s.id AS id, s.text AS text, s.status AS status, \
                 s.result_summary AS result, s.order AS ord ORDER BY ord, id",
                json!({"g": goal}),
            )?;
            let mut items = Vec::new();
            if let Some(r) = rows.first() {
                items.push(Item {
                    id: goal.clone(),
                    label: "Goal".into(),
                    text: format!("Goal: {}", s(&r["goal"])),
                    score: 1.0,
                    reason: "pinned goal".into(),
                });
            }
            for r in rows.iter().filter(|r| !r["id"].is_null()) {
                let active = input.active_subgoal.as_deref() == r["id"].as_str();
                let mut line = format!(
                    "{} [{}] {}",
                    if active { "→" } else { "-" },
                    r["status"].as_str().unwrap_or("open"),
                    s(&r["text"])
                );
                if let Some(res) = r["result"].as_str() {
                    line.push_str(&format!(" — result: {res}"));
                }
                line.push_str(&format!(" ({})", s(&r["id"])));
                items.push(Item {
                    id: s(&r["id"]),
                    label: "Subgoal".into(),
                    text: line,
                    score: 1.0,
                    reason: "plan tree".into(),
                });
            }
            let c = cap(self.cfg.cap_pinned);
            let mut t = 0;
            items.retain(|i| {
                let n = est_tokens(&i.text) + 2;
                let keep = t + n <= c || i.label == "Goal";
                if keep {
                    t += n;
                }
                keep
            });
            sections.push(("pinned", items, t));
        }

        // 2. Active-subgoal neighbourhood (k hops).
        if let Some(sub) = &input.active_subgoal {
            let hops = self.cfg.subgoal_hops.clamp(1, 4);
            let rows = self.graph.query_sync(
                &format!(
                    "MATCH p = (s:Subgoal {{id: $sub}})-[*1..{hops}]-(n) \
                     WHERE (n:Claim OR n:Question OR n:Entity OR n:Fact) AND n.session = $s \
                     AND coalesce(n.active, true) = true \
                     WITH n, min(length(p)) AS hops \
                     RETURN n.id AS id, labels(n)[0] AS label, coalesce(n.text, n.name) AS text, \
                     n.created_at AS t, vector.similarity.cosine(n.embedding, $q) AS sim, hops LIMIT 200"
                ),
                json!({"sub": sub, "s": sess, "q": qv}),
            )?;
            let cands = rows
                .iter()
                .map(|r| Cand {
                    id: s(&r["id"]),
                    label: s(&r["label"]),
                    text: format!("{}: {}", s(&r["label"]), s(&r["text"])),
                    sim: r["sim"].as_f64(),
                    graph: 1.0 / r["hops"].as_f64().unwrap_or(2.0).max(1.0),
                    created_at: s(&r["t"]),
                    reason: format!("{} hop(s) from active subgoal", r["hops"]),
                })
                .collect();
            let (items, t) = pack(w, cands, cap(self.cfg.cap_neighbourhood));
            sections.push(("neighbourhood", items, t));
        }

        // 3. Derived values relevant to the focus.
        let focus_l = input.focus.to_lowercase();
        let rows = self.graph.query_sync(
            "MATCH (d:Derived {session: $s}) \
             RETURN d.id AS id, d.key AS key, d.value_json AS v, d.grp AS grp, d.computed_at AS t, \
             d.stale AS stale, vector.similarity.cosine(d.embedding, $q) AS sim \
             ORDER BY coalesce(sim, 0.0) DESC LIMIT 80",
            json!({"s": sess, "q": qv}),
        )?;
        let cands = rows
            .iter()
            .map(|r| {
                let grp = s(&r["grp"]).to_lowercase();
                let overlap = !grp.is_empty() && focus_l.contains(&grp);
                Cand {
                    id: s(&r["id"]),
                    label: "Derived".into(),
                    text: format!(
                        "{} = {}{}",
                        s(&r["key"]),
                        s(&r["v"]),
                        if r["stale"].as_bool() == Some(true) {
                            " (stale)"
                        } else {
                            ""
                        }
                    ),
                    sim: r["sim"].as_f64(),
                    graph: if overlap { 1.0 } else { 0.0 },
                    created_at: s(&r["t"]),
                    reason: if overlap {
                        "entity overlap".into()
                    } else {
                        "similar to focus".into()
                    },
                }
            })
            .collect();
        let (items, t) = pack(w, cands, cap(self.cfg.cap_derived));
        sections.push(("derived", items, t));

        // 4. Frontier: open questions (+ give-up block).
        let rows = self.graph.query_sync(
            "MATCH (q:Question {session: $s}) WHERE coalesce(q.status, 'open') = 'open' \
             RETURN q.id AS id, q.text AS text, q.created_at AS t, \
             vector.similarity.cosine(q.embedding, $q) AS sim LIMIT 50",
            json!({"s": sess, "q": qv}),
        )?;
        let cands = rows
            .iter()
            .map(|r| Cand {
                id: s(&r["id"]),
                label: "Question".into(),
                text: format!("Open question: {} ({})", s(&r["text"]), s(&r["id"])),
                sim: r["sim"].as_f64(),
                graph: 0.5,
                created_at: s(&r["t"]),
                reason: "open question".into(),
            })
            .collect();
        let fcap = cap(self.cfg.cap_frontier);
        let block_t = input.frontier.as_deref().map(est_tokens).unwrap_or(0);
        let (items, t) = pack(w, cands, fcap.saturating_sub(block_t));
        sections.push(("frontier", items, t + block_t));

        // 5. Recalled items + proactive hints (already scored by recall).
        let rcap = cap(self.cfg.cap_recalled);
        let mut rt = 0;
        let mut recalled = Vec::new();
        for it in input.recalled.iter().chain(&input.hints) {
            let n = est_tokens(&it.text) + 4;
            if rt + n <= rcap && !recalled.iter().any(|x: &Item| x.id == it.id) {
                rt += n;
                recalled.push(it.clone());
            }
        }
        sections.push(("recalled", recalled, rt));

        // Render the working set.
        let mut ws = String::new();
        let mut included = Vec::new();
        let mut section_tokens = BTreeMap::new();
        for (name, items, t) in &sections {
            used += t;
            section_tokens.insert(name.to_string(), *t);
            let title = match *name {
                "pinned" => "Goal and plan",
                "neighbourhood" => "Around the active subgoal",
                "derived" => "Derived values (computed by rules; call explain(key) for provenance)",
                "frontier" => "Frontier",
                _ => "Recalled",
            };
            let hint_ids: Vec<&str> = input.hints.iter().map(|h| h.id.as_str()).collect();
            if items.is_empty() && !(*name == "frontier" && input.frontier.is_some()) {
                continue;
            }
            ws.push_str(&format!("\n## {title}\n"));
            if *name == "frontier"
                && let Some(b) = &input.frontier
            {
                ws.push_str(b);
                ws.push('\n');
            }
            for (rank, it) in items.iter().enumerate() {
                let prefix = if *name == "recalled" && hint_ids.contains(&it.id.as_str()) {
                    "(you saw related information earlier) "
                } else {
                    ""
                };
                ws.push_str(&format!("- {prefix}{} [{}]\n", it.text, it.id));
                included.push(Included {
                    id: it.id.clone(),
                    label: it.label.clone(),
                    section: name.to_string(),
                    rank,
                    tokens: est_tokens(&it.text) + 4,
                    score: it.score,
                    reason: it.reason.clone(),
                });
            }
        }
        if let Some(sum) = input.summary.as_deref().filter(|x| !x.trim().is_empty()) {
            let scap = cap(self.cfg.cap_recent) / 2;
            let mut text = sum.to_string();
            while est_tokens(&text) > scap && text.contains('\n') {
                // Keep the newest lines.
                text = text
                    .split_once('\n')
                    .map(|x| x.1.to_string())
                    .unwrap_or_default();
            }
            let t = est_tokens(&text);
            used += t;
            section_tokens.insert("summary".into(), t);
            ws.push_str(&format!("\n## Earlier turns (rolling summary)\n{text}\n"));
        }
        let system = if ws.is_empty() {
            input.system.clone()
        } else {
            format!("{}\n\n# Working set{ws}", input.system)
        };

        // 6. Recent turns verbatim, with whatever budget is left (at least the last group).
        let remaining = budget.saturating_sub(used);
        let groups = turn_groups(&input.recent);
        let mut kept: Vec<&[Message]> = Vec::new();
        let mut rtok = 0;
        for g in groups.iter().rev().take(self.cfg.recent_turns.max(1) * 2) {
            let n: usize = g.iter().map(|m| est_tokens(&m.content) + 4).sum();
            if !kept.is_empty() && rtok + n > remaining {
                break;
            }
            rtok += n;
            kept.push(g);
        }
        kept.reverse();
        let recent_kept: usize = kept.iter().map(|g| g.len()).sum();
        let mut messages = vec![Message::system(system)];
        // Providers (Gemini, Anthropic) reject a conversation whose first turn is the assistant's;
        // trimming can drop the opening user message, so stand in for it.
        if kept.first().is_some_and(|g| g[0].role != MsgRole::User) {
            let m = Message::user(RESUME_NOTE);
            rtok += est_tokens(&m.content) + 4;
            messages.push(m);
        }
        section_tokens.insert("recent".into(), rtok);
        used += rtok;

        for g in kept {
            messages.extend(g.iter().cloned());
        }

        let snapshot_id = self.record(input, &included, used, &section_tokens)?;
        span.record("tokens_used", used);
        span.record("items", included.len());
        Ok(Compiled {
            messages,
            snapshot_id,
            budget,
            tokens_used: used,
            section_tokens,
            included,
            recent_kept,
            recent_dropped: input.recent.len() - recent_kept,
        })
    }

    fn record(
        &self,
        input: &CompileInput,
        included: &[Included],
        used: usize,
        section_tokens: &BTreeMap<String, usize>,
    ) -> Result<String> {
        self.graph.write_sync(|tx| {
            let id = tx.create(
                Label::ContextSnapshot,
                json!({
                    "session": input.session, "turn_index": input.turn_index,
                    "budget": self.cfg.budget_tokens, "tokens_used": used,
                    "sections_json": serde_json::to_string(section_tokens).unwrap_or_default(),
                }),
            )?;
            let mut by_label: BTreeMap<&str, Vec<Json>> = BTreeMap::new();
            for i in included {
                by_label.entry(i.label.as_str()).or_default().push(json!({
                    "id": i.id, "rank": i.rank, "tokens": i.tokens, "section": i.section,
                    "reason": i.reason, "score": i.score,
                }));
            }
            for (label, rows) in by_label {
                let Some(l) = Label::parse(label) else { continue };
                tx.run(
                    &format!(
                        "MATCH (c:ContextSnapshot {{id: $c}}) UNWIND $rows AS r MATCH (n:{l} {{id: r.id}}) \
                         CREATE (c)-[:INCLUDED {{rank: r.rank, tokens: r.tokens, section: r.section, \
                         reason: r.reason, score: r.score}}]->(n)"
                    ),
                    json!({"c": id, "rows": rows}),
                )?;
            }
            if let Some(t) = &input.turn_id {
                tx.link((Label::ContextSnapshot, &id), Rel::SnapshotOf, (Label::Turn, t), json!(null))?;
            }
            Ok::<_, folio_graph::GraphError>(id)
        })
    }
}

/// Split a conversation into groups that must stay together: a user message, or an assistant
/// message plus the tool results answering its calls.
fn turn_groups(msgs: &[Message]) -> Vec<&[Message]> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..=msgs.len() {
        let boundary = i == msgs.len() || !matches!(msgs[i].role, MsgRole::Tool);
        if boundary {
            out.push(&msgs[start..i]);
            start = i;
        }
    }
    out
}
