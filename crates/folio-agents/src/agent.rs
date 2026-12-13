//! The agent loop (SPEC §10). An orchestrator plans the goal into subgoals; then, by strategy
//! (chosen per model with UCB1, or manually):
//! - `isolate`: one sub-agent per subgoal, each with a fresh compiled context scoped to its
//!   subgoal, all reading and writing the same graph; each sub-agent's turns collapse into one
//!   `RESULT_OF` artifact; the orchestrator then sees only the summaries and the findings;
//! - `compile`: one agent with the compiled working set;
//! - `compile_summary`: the same plus a rolling summary of older turns.
//!
//! Every turn the prompt is compiled from the graph (folio-context); large outputs are folded;
//! searches are remembered; a document is read once per session; findings are claims with
//! quoted evidence; a give-up detector (heuristics, then the CLASSIFIER model only when unsure)
//! injects a frontier block; a verifier gates `finish`.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use folio_context::compiler::Item;
use folio_context::fold::head_summary;
use folio_context::{CompileInput, Compiler, Folder, Recall};
use folio_core::{Config, Role, est_tokens};
use folio_derive::{Derive, FactOp, NewFact, RuleSpec};
use folio_graph::{Exec, Graph, Label, Rel, SearchOpts, SharedEmbedder, hybrid_search};
use folio_llm::{ChatRequest, Llm, Message, MsgRole, ToolCall, ToolSpec};
use futures::StreamExt;
use serde::Serialize;
use serde_json::{Value as Json, json};

pub use crate::giveup::looks_like_giveup;
use crate::giveup::{self, Detection};
use crate::memory::{Bus, Memory};
use crate::strategy::{self, Strategy, StrategyChoice};
use crate::{AgentError, Result};

/// Live progress callback: `(kind, payload)` — plan, strategy, subagent_start, subagent_done,
/// turn, tool, fold, recall, derived, giveup, verify, verdict.
pub type EventSink = Arc<dyn Fn(&str, Json) + Send + Sync>;

#[derive(Debug, Clone)]
pub struct RunOpts {
    pub max_turns: usize,
    pub strategy: StrategyChoice,
}

impl RunOpts {
    pub fn new(max_turns: usize) -> Self {
        Self {
            max_turns,
            strategy: StrategyChoice::Auto,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct RunResult {
    pub session: String,
    pub answer: Option<String>,
    pub claims: Vec<String>,
    pub verified: bool,
    pub abstained: Option<String>,
    pub turns: usize,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub peak_context_tokens: usize,
    pub avg_context_tokens: usize,
    pub giveups_detected: usize,
    pub classifier_calls: usize,
    pub tool_calls: usize,
    pub folds: usize,
    pub recalls: usize,
    pub subagents: usize,
    pub strategy: String,
    pub strategy_reason: String,
    pub reward: f64,
    pub latency_ms: u64,
}

pub struct Agent {
    pub cfg: Arc<Config>,
    pub graph: Graph,
    pub derive: Arc<Derive>,
    pub llm: Arc<Llm>,
    pub embedder: SharedEmbedder,
    compiler: Compiler,
    folder: Folder,
    recall: Recall,
    sink: Option<EventSink>,
    bus: Option<Bus>,
    session: std::sync::Mutex<String>,
    turn_counter: AtomicI64,
}

/// Who runs a loop.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Scope {
    /// The orchestrator / single agent; `summary` = rolling summary of older turns.
    #[default]
    Orchestrator,
    OrchestratorSummary,
    /// A sub-agent working on subgoal `index`.
    Sub(usize),
}

/// Mutable loop state (one per agent loop).
#[derive(Default)]
struct State {
    session: String,
    task: String,
    goal_id: String,
    subgoals: Vec<(String, String)>,
    active: Option<usize>,
    convo: Vec<Message>,
    subgoal_start: usize,
    recalled: Vec<Item>,
    hints: Vec<Item>,
    new_nodes: Vec<String>,
    finished: Option<(String, Vec<String>)>,
    /// Sub-agent: completed with this summary.
    sub_done: Option<String>,
    /// Frontier block for the next compiled context (give-up detected).
    frontier: Option<String>,
    /// `orchestrator` or the sub-agent's subgoal id.
    agent: String,
    scope: Scope,
}

/// Counters of one loop.
#[derive(Default)]
struct LoopOut {
    turns: usize,
    tokens_in: u64,
    tokens_out: u64,
    peak: usize,
    context_sum: usize,
    giveups: usize,
    classifier_calls: usize,
    tool_calls: usize,
    folds: usize,
    recalls: usize,
}

impl LoopOut {
    fn add(&mut self, o: &LoopOut) {
        self.turns += o.turns;
        self.tokens_in += o.tokens_in;
        self.tokens_out += o.tokens_out;
        self.peak = self.peak.max(o.peak);
        self.context_sum += o.context_sum;
        self.giveups += o.giveups;
        self.classifier_calls += o.classifier_calls;
        self.tool_calls += o.tool_calls;
        self.folds += o.folds;
        self.recalls += o.recalls;
    }
}

const SYSTEM: &str = "You are a Folio research agent. Your memory is a graph; every turn your context is \
compiled from it (goal and plan, items around the active subgoal, derived values, open questions, recalled \
items, and the last few turns). Older turns are filed away: use recall(query) to bring things back.\n\
Method:\n\
- Work through the plan's subgoals in order. search(query) the corpus, read(doc_id) promising documents. \
A document is read once per session: reading it again returns what was filed from it.\n\
- Record findings as claims with exact quotes from the documents as evidence (add_claim). Quotes are checked.\n\
- Record structured facts with add_fact and policies/definitions with add_rule (JSON rule DSL); Derive then \
computes values and keeps them current; derive(key)/explain(key) read them.\n\
- Track open questions with add_question / answer_question. mark_dead_end useless documents or searches.\n\
- When a subgoal is done call complete_subgoal(subgoal_id, summary).\n\
- Finish with finish(answer, claim_ids, confidence) citing the claims that support the answer. The answer is \
verified: every cited claim needs quoted evidence and no contradiction.\n\
Prefer acting with tools over talking. Never invent sources.";

const SUBAGENT_SYSTEM: &str = "You are a Folio sub-agent. You work on ONE subgoal of a larger task; other \
sub-agents work on the other subgoals and share the same memory graph with you. Your context is compiled from \
that graph every turn (the goal and plan, items around your subgoal, derived values, open questions, recalled \
items, and your last few turns): check what is already known before searching, and use recall(query) to pull in \
findings of earlier sub-agents.\n\
Method:\n\
- search(query) the corpus and read(doc_id) promising documents. A document is read once per session: if \
another sub-agent read it, read returns what was filed from it.\n\
- Record findings as claims with exact quotes from the documents (add_claim); quotes are checked. Record facts \
with add_fact, policies with add_rule (JSON rule DSL), open questions with add_question.\n\
- When your subgoal is done, call complete_subgoal(subgoal_id, summary). The summary is all the orchestrator \
sees of your work besides the graph: state the findings and cite claim ids.\n\
Prefer acting with tools over talking. Never invent sources.";

fn tool(name: &str, description: &str, params: Json) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: description.into(),
        parameters: params,
    }
}

fn obj(props: Json, required: &[&str]) -> Json {
    json!({"type": "object", "properties": props, "required": required})
}

pub fn tool_specs() -> Vec<ToolSpec> {
    let s = json!({"type": "string"});
    vec![
        tool(
            "search",
            "Search the document corpus. Repeated or near-duplicate searches return remembered results.",
            obj(json!({"query": s}), &["query"]),
        ),
        tool(
            "read",
            "Read a document by id (once per session; later reads return what was filed from it).",
            obj(json!({"doc_id": s}), &["doc_id"]),
        ),
        tool(
            "recall",
            "Retrieve filed knowledge (facts, derived values, claims, artifacts, docs) from memory.",
            obj(json!({"query": s, "k": {"type": "integer"}}), &["query"]),
        ),
        tool(
            "add_fact",
            "Record an atomic fact (subject, predicate, object/value). functional=true if the subject has one value for the predicate at a time.",
            obj(
                json!({"subject": s, "predicate": s, "object": s, "value_num": {"type": "number"},
                       "entity_type": s, "functional": {"type": "boolean"}}),
                &["subject", "predicate"],
            ),
        ),
        tool(
            "retract_fact",
            "Retract an earlier fact (cancellation, correction).",
            obj(
                json!({"subject": s, "predicate": s, "object": s}),
                &["subject", "predicate"],
            ),
        ),
        tool(
            "add_claim",
            "Record a finding with evidence quotes copied exactly from documents.",
            obj(
                json!({"text": s, "confidence": {"type": "number"},
                       "evidence": {"type": "array", "items": obj(json!({"doc_id": s, "quote": s}), &["doc_id", "quote"])}}),
                &["text", "evidence"],
            ),
        ),
        tool(
            "contradict_claim",
            "Attach evidence that contradicts a claim.",
            obj(
                json!({"claim_id": s, "doc_id": s, "quote": s}),
                &["claim_id", "doc_id", "quote"],
            ),
        ),
        tool(
            "add_question",
            "Add an open question to the frontier.",
            obj(json!({"text": s}), &["text"]),
        ),
        tool(
            "answer_question",
            "Mark a question answered by a claim.",
            obj(
                json!({"question_id": s, "claim_id": s}),
                &["question_id", "claim_id"],
            ),
        ),
        tool(
            "add_rule",
            "Add a derivation rule (JSON rule DSL: kinds count|sum|min|max|avg|latest|exists|window|expr).",
            obj(
                json!({"spec": {"type": "object"}, "source_text": s}),
                &["spec"],
            ),
        ),
        tool(
            "derive",
            "Current value of a derived key.",
            obj(json!({"key": s}), &["key"]),
        ),
        tool(
            "explain",
            "Derivation tree of a derived key (inputs down to facts and sources).",
            obj(json!({"key": s}), &["key"]),
        ),
        tool(
            "mark_dead_end",
            "Mark a document, query or subgoal as a dead end so it is not revisited.",
            obj(
                json!({"target_id": s, "reason": s}),
                &["target_id", "reason"],
            ),
        ),
        tool(
            "complete_subgoal",
            "Close a subgoal with a short result summary.",
            obj(
                json!({"subgoal_id": s, "summary": s}),
                &["subgoal_id", "summary"],
            ),
        ),
        tool(
            "finish",
            "Give the final answer, citing supporting claim ids, with your confidence (0-1).",
            obj(
                json!({"answer": s, "claim_ids": {"type": "array", "items": s},
                       "confidence": {"type": "number"}}),
                &["answer", "claim_ids"],
            ),
        ),
    ]
}

fn arg<'a>(a: &'a Json, k: &str) -> &'a str {
    a.get(k).and_then(Json::as_str).unwrap_or("")
}

fn norm_ws(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn normalize_query(q: &str) -> String {
    let mut t: Vec<String> = folio_graph::embed::tokens(q)
        .into_iter()
        .filter(|t| t.len() > 1)
        .collect();
    t.sort();
    t.dedup();
    t.join(" ")
}

fn label_of(id: &str) -> Option<Label> {
    let p = id.split('_').next()?;
    Label::ALL.iter().copied().find(|l| l.id_prefix() == p)
}

fn sync<T>(f: impl FnOnce() -> T) -> T {
    tokio::task::block_in_place(f)
}

/// Deterministic rolling summary of every turn older than the last `keep` messages: one line
/// per assistant message (its text and tool calls) and per tool result. No LLM call.
fn rolling_summary(convo: &[Message], keep: usize) -> Option<String> {
    if convo.len() <= keep {
        return None;
    }
    let mut lines = Vec::new();
    for m in &convo[..convo.len() - keep] {
        match m.role {
            MsgRole::Assistant => {
                let calls: Vec<String> = m
                    .tool_calls
                    .iter()
                    .map(|c| {
                        let a = c.arguments.to_string();
                        format!("{}({})", c.name, a.chars().take(60).collect::<String>())
                    })
                    .collect();
                let text = head_summary(&m.content, 140);
                match (text.is_empty(), calls.is_empty()) {
                    (true, true) => {}
                    (false, true) => lines.push(format!("- you said: {text}")),
                    (true, false) => lines.push(format!("- you called {}", calls.join(", "))),
                    (false, false) => {
                        lines.push(format!("- you said: {text}; called {}", calls.join(", ")))
                    }
                }
            }
            MsgRole::Tool => {
                let first = m.content.lines().next().unwrap_or("");
                lines.push(format!(
                    "  -> {}",
                    first.chars().take(110).collect::<String>()
                ));
            }
            _ => {}
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

impl Agent {
    pub fn new(mem: &Memory) -> Self {
        let cfg = mem.cfg();
        Self {
            compiler: Compiler::new(mem.graph.clone(), mem.embedder.clone(), cfg.context.clone()),
            folder: Folder::new(
                mem.graph.clone(),
                mem.embedder.clone(),
                cfg.fold.max_inline_tokens,
            ),
            recall: Recall::new(mem.graph.clone(), mem.embedder.clone(), cfg.recall.rrf_k),
            graph: mem.graph.clone(),
            derive: mem.derive.clone(),
            llm: mem.llm(),
            embedder: mem.embedder.clone(),
            cfg,
            sink: None,
            bus: Some(mem.bus.clone()),
            session: std::sync::Mutex::new(String::new()),
            turn_counter: AtomicI64::new(0),
        }
    }

    /// Use these models instead of the configured ones (the demo replays from its cache).
    pub fn with_llm(mut self, llm: Arc<Llm>) -> Self {
        self.llm = llm;
        self
    }

    pub fn with_sink(mut self, sink: EventSink) -> Self {
        self.sink = Some(sink);
        self
    }

    fn emit(&self, kind: &str, payload: Json) {
        if let Some(b) = &self.bus {
            let session = self.session.lock().map(|s| s.clone()).unwrap_or_default();
            let _ = b.send(
                json!({"kind": kind, "session": session, "data": payload.clone(),
                                  "at": folio_core::now_rfc3339()}),
            );
        }
        if let Some(s) = &self.sink {
            s(kind, payload);
        }
    }

    fn set_session(&self, session: &str) {
        if let Ok(mut s) = self.session.lock() {
            *s = session.to_string();
        }
    }

    /// Run a task to completion (or `max_turns`).
    pub async fn run(&self, session: &str, task: &str, opts: &RunOpts) -> Result<RunResult> {
        let span = tracing::info_span!(
            "invoke_agent",
            gen_ai.operation.name = "invoke_agent",
            gen_ai.agent.name = "orchestrator",
            folio.session = session
        );
        let _g = span.enter();
        self.set_session(session);
        let started = std::time::Instant::now();
        let mut st = State {
            session: session.into(),
            task: task.into(),
            agent: "orchestrator".into(),
            ..Default::default()
        };
        self.turn_counter.store(0, Ordering::SeqCst);
        self.start(&mut st).await?;
        let model = self.llm.role(Role::Orchestrator).model_id().to_string();
        let sel = sync(|| {
            strategy::select(
                &self.graph,
                session,
                &model,
                opts.strategy,
                self.cfg.agents.strategy_ucb_c,
            )
        })?;
        self.emit(
            "strategy",
            json!({"strategy": sel.strategy, "reason": sel.reason, "scores": sel.scores,
                   "decision": sel.decision_id, "model": model}),
        );
        self.execute(st, sel.strategy, sel.reason, opts, started)
            .await
    }

    /// Continue a session from its last completed turn (all state is in the graph). Works with a
    /// different model than the one that started it (hand-off). Keeps the run's strategy.
    pub async fn resume(&self, session: &str, opts: &RunOpts) -> Result<RunResult> {
        let span = tracing::info_span!(
            "invoke_agent",
            gen_ai.operation.name = "invoke_agent",
            gen_ai.agent.name = "orchestrator",
            folio.session = session,
            folio.resume = true
        );
        let _g = span.enter();
        self.set_session(session);
        let started = std::time::Instant::now();
        let p = json!({"s": session});
        let (head, subs, turns, last_idx, decision) = sync(|| -> folio_graph::Result<_> {
            let head = self.graph.query_sync(
                "MATCH (ss:Session {id: $s})-[:HAS_GOAL]->(g:Goal) RETURN g.id AS goal, g.text AS task, ss.status AS status",
                p.clone(),
            )?;
            let subs = self.graph.query_sync(
                "MATCH (g:Goal {session: $s})-[:DECOMPOSES]->(x:Subgoal) RETURN x.id AS id, x.text AS text, x.status AS st ORDER BY x.order",
                p.clone(),
            )?;
            let turns = self.graph.query_sync(
                "MATCH (t:Turn {session: $s}) WHERE t.messages_json IS NOT NULL \
                 AND coalesce(t.agent, 'orchestrator') = 'orchestrator' \
                 RETURN t.index AS i, t.messages_json AS m ORDER BY i",
                p.clone(),
            )?;
            let last = self.graph.query_sync(
                "MATCH (t:Turn {session: $s}) RETURN max(t.index) AS i",
                p.clone(),
            )?;
            let decision = self.graph.query_sync(
                "MATCH (d:Decision {session: $s, kind: 'strategy'}) RETURN d.choice AS c, d.text AS why \
                 ORDER BY d.created_at DESC LIMIT 1",
                p.clone(),
            )?;
            Ok((head, subs, turns, last, decision))
        })?;
        let Some(h) = head.first() else {
            return Err(AgentError::BadOutput(format!(
                "no agent session '{session}' to resume"
            )));
        };
        let mut st = State {
            session: session.into(),
            task: h["task"].as_str().unwrap_or_default().into(),
            goal_id: h["goal"].as_str().unwrap_or_default().into(),
            agent: "orchestrator".into(),
            ..Default::default()
        };
        st.subgoals = subs
            .iter()
            .map(|r| {
                (
                    r["id"].as_str().unwrap_or_default().into(),
                    r["text"].as_str().unwrap_or_default().into(),
                )
            })
            .collect();
        st.active = subs.iter().position(|r| r["st"].as_str() != Some("done"));
        st.convo.push(Message::user(format!("Task: {}", st.task)));
        for t in &turns {
            if let Some(m) = t["m"]
                .as_str()
                .and_then(|m| serde_json::from_str::<Vec<Message>>(m).ok())
            {
                st.convo.extend(m);
            }
        }
        st.convo.push(Message::user(
            "(Resumed after an interruption. Continue from where you left off.)",
        ));
        st.subgoal_start = st.convo.len();
        let next = last_idx
            .first()
            .and_then(|r| r["i"].as_i64())
            .map(|i| i + 1)
            .unwrap_or(0);
        self.turn_counter.store(next, Ordering::SeqCst);
        sync(|| {
            self.graph.query_sync(
                "MATCH (ss:Session {id: $s}) SET ss.status = 'running'",
                p.clone(),
            )
        })?;
        let (strategy, reason) = match opts.strategy {
            StrategyChoice::Fixed(x) => (x, format!("manual choice on resume: {}", x.as_str())),
            StrategyChoice::Auto => decision
                .first()
                .and_then(|r| r["c"].as_str())
                .and_then(Strategy::parse)
                .map(|x| {
                    (
                        x,
                        format!("resumed with the run's strategy: {}", x.as_str()),
                    )
                })
                .unwrap_or((Strategy::Compile, "no recorded strategy; compile".into())),
        };
        self.emit(
            "resume",
            json!({"session": session, "from_turn": next, "strategy": strategy}),
        );
        self.execute(st, strategy, reason, opts, started).await
    }

    /// Run the plan with `strategy`, then record the outcome.
    async fn execute(
        &self,
        mut st: State,
        strategy: Strategy,
        reason: String,
        opts: &RunOpts,
        started: std::time::Instant,
    ) -> Result<RunResult> {
        let mut total = LoopOut::default();
        let mut subagents = 0;
        match strategy {
            Strategy::Compile | Strategy::CompileSummary => {
                st.scope = if strategy == Strategy::CompileSummary {
                    Scope::OrchestratorSummary
                } else {
                    Scope::Orchestrator
                };
                if st.active.is_none() {
                    st.active = (!st.subgoals.is_empty()).then_some(0);
                }
                let out = self.run_loop(&mut st, opts.max_turns).await?;
                total.add(&out);
            }
            Strategy::Isolate => {
                let pending: Vec<usize> = sync(|| -> folio_graph::Result<Vec<usize>> {
                    let mut v = Vec::new();
                    for (i, (id, _)) in st.subgoals.iter().enumerate() {
                        let r = self.graph.query_sync(
                            "MATCH (x:Subgoal {id: $id}) RETURN x.status AS st",
                            json!({"id": id}),
                        )?;
                        if r.first().and_then(|r| r["st"].as_str()) != Some("done") {
                            v.push(i);
                        }
                    }
                    Ok(v)
                })?;
                subagents = pending.len();
                // Keep a fifth of the run (at least 6 turns) for the orchestrator to check the
                // findings and finish; the sub-agents share the rest.
                let reserve = (opts.max_turns / 5).max(6);
                let per_sub = self
                    .cfg
                    .agents
                    .subagent_max_turns
                    .min(opts.max_turns.saturating_sub(reserve) / pending.len().max(1))
                    .max(2);
                let base = (
                    st.session.clone(),
                    st.task.clone(),
                    st.goal_id.clone(),
                    st.subgoals.clone(),
                );
                let n = self.cfg.agents.max_concurrent_subagents.max(1);
                let results: Vec<Result<LoopOut>> = futures::stream::iter(pending)
                    .map(|i| self.run_subagent(&base, i, per_sub))
                    .buffer_unordered(n)
                    .collect()
                    .await;
                for r in results {
                    total.add(&r?);
                }
                // The orchestrator assembles the answer from the summaries and the findings.
                let summary = sync(|| self.subagent_digest(&st.session))?;
                st.scope = Scope::Orchestrator;
                st.active = None;
                st.convo = vec![
                    Message::user(format!("Task: {}", st.task)),
                    Message::user(format!(
                        "Your sub-agents have worked through the plan. Their results (the full transcripts are \
                         filed in the graph; findings are in your working set and in recall):\n{summary}\n\n\
                         Check the findings against the task, fill real gaps with the tools if needed, then call \
                         finish(answer, claim_ids, confidence) citing claim ids."
                    )),
                ];
                st.subgoal_start = st.convo.len();
                let left = opts.max_turns.saturating_sub(total.turns).max(4);
                let out = self.run_loop(&mut st, left).await?;
                total.add(&out);
            }
        }
        self.finalize(&st, strategy, reason, total, subagents, started)
    }

    /// One sub-agent on subgoal `i` with its own conversation and a context scoped to it.
    async fn run_subagent(
        &self,
        base: &(String, String, String, Vec<(String, String)>),
        i: usize,
        max_turns: usize,
    ) -> Result<LoopOut> {
        let (session, task, goal, subgoals) = base;
        let (sid, text) = subgoals[i].clone();
        let span = tracing::info_span!(
            "invoke_agent",
            gen_ai.operation.name = "invoke_agent",
            gen_ai.agent.name = "subagent",
            folio.subgoal = %sid
        );
        let _g = span.enter();
        let mut st = State {
            session: session.clone(),
            task: task.clone(),
            goal_id: goal.clone(),
            subgoals: subgoals.clone(),
            active: Some(i),
            agent: sid.clone(),
            scope: Scope::Sub(i),
            ..Default::default()
        };
        st.convo.push(Message::user(format!(
            "Overall task: {task}\nYour subgoal ({sid}): {text}\nWork only on this subgoal, then call \
             complete_subgoal(\"{sid}\", summary)."
        )));
        sync(|| {
            self.graph.auto().set(
                Label::Subgoal,
                &sid,
                json!({"status": "active", "agent": sid}),
            )
        })?;
        self.emit(
            "subagent_start",
            json!({"subgoal": sid, "text": text, "index": i, "max_turns": max_turns}),
        );
        let out = self.run_loop(&mut st, max_turns).await?;
        let (status, summary, artifact) = match &st.sub_done {
            Some(sum) => {
                let art = sync(|| {
                    self.graph.query_sync(
                        "MATCH (a:Artifact)-[:RESULT_OF]->(:Subgoal {id: $id}) RETURN a.id AS id \
                         ORDER BY a.created_at DESC LIMIT 1",
                        json!({"id": sid}),
                    )
                })?;
                (
                    "done",
                    sum.clone(),
                    art.first().and_then(|r| r["id"].as_str()).map(String::from),
                )
            }
            None => {
                // Out of turns: file what it did and mark the subgoal failed.
                let last = st
                    .convo
                    .iter()
                    .rev()
                    .find(|m| m.role == MsgRole::Assistant && !m.content.trim().is_empty())
                    .map(|m| head_summary(&m.content, 300))
                    .unwrap_or_default();
                let sum = format!("(incomplete after {max_turns} turns) {last}");
                let transcript = transcript_of(&st.convo);
                let art = sync(|| {
                    let a = self
                        .folder
                        .collapse_subgoal(session, &sid, &sum, &transcript)?;
                    self.graph
                        .auto()
                        .set(Label::Subgoal, &sid, json!({"status": "failed"}))?;
                    Ok::<_, folio_graph::GraphError>(a)
                })?;
                ("failed", sum, Some(art))
            }
        };
        self.emit(
            "subagent_done",
            json!({"subgoal": sid, "index": i, "status": status, "summary": summary, "artifact": artifact,
                   "turns": out.turns, "tokens": out.tokens_in + out.tokens_out}),
        );
        Ok(out)
    }

    /// Sub-agent results for the orchestrator: subgoal, status, summary; then the claims.
    fn subagent_digest(&self, session: &str) -> folio_graph::Result<String> {
        let subs = self.graph.query_sync(
            "MATCH (g:Goal {session: $s})-[:DECOMPOSES]->(x:Subgoal) RETURN x.id AS id, x.text AS text, \
             x.status AS st, x.result_summary AS sum ORDER BY x.order",
            json!({"s": session}),
        )?;
        let claims = self.graph.query_sync(
            "MATCH (c:Claim {session: $s}) RETURN c.id AS id, c.text AS text, \
             COUNT { MATCH (c)-[:SUPPORTED_BY]->(e:Evidence) WHERE e.verified = true } AS sup \
             ORDER BY c.created_at LIMIT 40",
            json!({"s": session}),
        )?;
        let mut out = String::new();
        for r in &subs {
            out.push_str(&format!(
                "- [{}] {} ({}): {}\n",
                r["st"].as_str().unwrap_or("open"),
                r["text"].as_str().unwrap_or(""),
                r["id"].as_str().unwrap_or(""),
                r["sum"].as_str().unwrap_or("(no summary)")
            ));
        }
        if !claims.is_empty() {
            out.push_str("\nClaims recorded:\n");
            for c in &claims {
                out.push_str(&format!(
                    "- {} [{}] ({} verified quote(s))\n",
                    c["text"].as_str().unwrap_or(""),
                    c["id"].as_str().unwrap_or(""),
                    c["sup"].as_i64().unwrap_or(0)
                ));
            }
        }
        Ok(out)
    }

    /// Create Session/Goal/Run, plan subgoals.
    async fn start(&self, st: &mut State) -> Result<()> {
        let s = st.session.clone();
        let task = st.task.clone();
        let docs = sync(|| {
            self.graph.query_sync(
                "MERGE (ss:Session {id: $s}) ON CREATE SET ss.created_at = $t, ss.session = $s \
                 SET ss.title = $title, ss.status = 'running', ss.mode = 'agent'",
                json!({"s": s, "t": folio_core::now_rfc3339(), "title": task.chars().take(80).collect::<String>()}),
            )?;
            self.graph.query_sync(
                "MATCH (d:Doc {session: $s}) RETURN d.id AS id, d.title AS title ORDER BY id LIMIT 80",
                json!({"s": s}),
            )
        })?;
        let titles: Vec<String> = docs
            .iter()
            .map(|r| {
                format!(
                    "- {} ({})",
                    r["title"].as_str().unwrap_or(""),
                    r["id"].as_str().unwrap_or("")
                )
            })
            .collect();
        let plan_req = ChatRequest::new(vec![
            Message::system("Decompose the task into 3 to 6 concrete, ordered subgoals an agent can work through \
                             with search/read tools. Return JSON {\"subgoals\": [{\"text\": ...}]}."),
            Message::user(format!("Task: {task}\n\nCorpus:\n{}", titles.join("\n"))),
        ])
        .with_json_schema(json!({"type": "object", "properties": {"subgoals": {"type": "array",
            "items": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}}},
            "required": ["subgoals"]}));
        let resp = self.llm.role(Role::Orchestrator).chat(plan_req).await?;
        let plan = resp
            .json()
            .map_err(|e| AgentError::BadOutput(format!("plan: {e}")))?;
        let mut texts: Vec<String> = plan["subgoals"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x["text"].as_str().map(String::from))
            .take(8)
            .collect();
        if texts.is_empty() {
            texts.push(task.clone());
        }
        let (goal_id, subs) = sync(|| {
            self.graph.write_sync(|tx| {
                let g = tx.create(Label::Goal, json!({"session": s, "text": task}))?;
                tx.link((Label::Session, &s), Rel::HasGoal, (Label::Goal, &g), json!(null))?;
                let mut subs = Vec::new();
                for (i, t) in texts.iter().enumerate() {
                    let v = self.embedder.embed_one(t)?;
                    let id = tx.create(
                        Label::Subgoal,
                        json!({"session": s, "text": t, "status": "open", "order": i as i64, "embedding": v}),
                    )?;
                    tx.link((Label::Goal, &g), Rel::Decomposes, (Label::Subgoal, &id), json!({"order": i as i64}))?;
                    subs.push((id, t.clone()));
                }
                tx.create(
                    Label::Run,
                    json!({"session": s, "started_at": folio_core::now_rfc3339(),
                           "config_json": serde_json::to_string(&self.cfg.models).unwrap_or_default()}),
                )?;
                Ok::<_, folio_graph::GraphError>((g, subs))
            })
        })?;
        self.emit(
            "plan",
            json!({"goal": goal_id, "task": task, "subgoals": subs}),
        );
        st.goal_id = goal_id;
        st.subgoals = subs;
        st.active = None;
        st.convo.push(Message::user(format!("Task: {}", st.task)));
        Ok(())
    }

    /// The turn loop of one agent (orchestrator, single agent, or sub-agent).
    async fn run_loop(&self, st: &mut State, max_turns: usize) -> Result<LoopOut> {
        let mut out = LoopOut::default();
        let sub = matches!(st.scope, Scope::Sub(_));
        let specs: Vec<ToolSpec> = tool_specs()
            .into_iter()
            .filter(|t| !(sub && t.name == "finish"))
            .collect();
        let role = if sub {
            Role::Subagent
        } else {
            Role::Orchestrator
        };
        let mut prev_turn: Option<String> = None;
        if let (Scope::Orchestrator | Scope::OrchestratorSummary, Some(i)) = (st.scope, st.active) {
            sync(|| {
                self.graph.auto().set(
                    Label::Subgoal,
                    &st.subgoals[i].0,
                    json!({"status": "active", "agent": "orchestrator"}),
                )
            })?;
        }
        for _ in 0..max_turns {
            let s = st.session.clone();
            let idx = self.turn_counter.fetch_add(1, Ordering::SeqCst);
            let agent = st.agent.clone();
            let subgoal = st.active.map(|i| st.subgoals[i].0.clone());
            let turn_id = sync(|| {
                self.graph.write_sync(|tx| {
                    let t = tx.create(
                        Label::Turn,
                        json!({"session": s, "index": idx, "role": if sub { "subagent" } else { "orchestrator" },
                               "agent": agent, "subgoal": subgoal, "started_at": folio_core::now_rfc3339()}),
                    )?;
                    if let Some(p) = &prev_turn {
                        tx.link((Label::Turn, p), Rel::Next, (Label::Turn, &t), json!(null))?;
                    }
                    Ok::<_, folio_graph::GraphError>(t)
                })
            })?;
            let active_text = st
                .active
                .map(|i| st.subgoals[i].1.clone())
                .unwrap_or_default();
            let last = st
                .convo
                .last()
                .map(|m| m.content.chars().take(400).collect::<String>())
                .unwrap_or_default();
            let summary = if st.scope == Scope::OrchestratorSummary {
                rolling_summary(&st.convo, self.cfg.context.recent_turns.max(1) * 3)
            } else {
                None
            };
            let input = CompileInput {
                session: s.clone(),
                turn_index: idx,
                turn_id: Some(turn_id.clone()),
                system: if sub { SUBAGENT_SYSTEM } else { SYSTEM }.into(),
                goal_id: Some(st.goal_id.clone()),
                active_subgoal: st.active.map(|i| st.subgoals[i].0.clone()),
                focus: format!("{}\n{active_text}\n{last}", st.task),
                recent: st.convo.clone(),
                recalled: std::mem::take(&mut st.recalled),
                hints: std::mem::take(&mut st.hints),
                frontier: st.frontier.take(),
                summary,
            };
            let compiled = sync(|| self.compiler.compile(&input))?;
            out.peak = out.peak.max(compiled.tokens_used);
            out.context_sum += compiled.tokens_used;
            self.emit(
                "turn",
                json!({"index": idx, "turn_id": turn_id, "agent": st.agent, "subgoal": input.active_subgoal,
                       "snapshot": compiled.snapshot_id, "tokens_used": compiled.tokens_used,
                       "budget": compiled.budget, "sections": compiled.section_tokens}),
            );

            let resp = self
                .llm
                .role(role)
                .chat(ChatRequest::new(compiled.messages.clone()).with_tools(specs.clone()))
                .await?;
            out.tokens_in += resp.usage.input_tokens;
            out.tokens_out += resp.usage.output_tokens;
            let convo_start = st.convo.len();
            st.convo.push(resp.to_message());

            if resp.tool_calls.is_empty() {
                let focus = if sub {
                    active_text.clone()
                } else {
                    st.task.clone()
                };
                let det =
                    giveup::detect(&self.llm.role(Role::Classifier), &focus, &resp.text, false)
                        .await;
                if det.classifier_called {
                    out.classifier_calls += 1;
                }
                if det.gave_up {
                    out.giveups += 1;
                    self.on_giveup(st, idx, &det)?;
                    st.convo.push(Message::user(
                        "That looks inconclusive. Don't give up: the Frontier section lists unread sources, open \
                         questions and unsearched entities. Continue with the tools.",
                    ));
                } else if sub {
                    st.convo.push(Message::user(
                        "Continue with the tools; call complete_subgoal(subgoal_id, summary) when your subgoal is done.",
                    ));
                } else {
                    st.convo.push(Message::user(
                        "Continue with the tools; call finish(answer, claim_ids, confidence) when the task is done.",
                    ));
                }
            }
            let working: BTreeSet<String> =
                compiled.included.iter().map(|i| i.id.clone()).collect();
            for call in &resp.tool_calls {
                out.tool_calls += 1;
                if call.name == "recall" {
                    out.recalls += 1;
                }
                let text = self.exec(st, call, &turn_id, &mut out).await?;
                st.convo.push(Message::tool_result(call.id.clone(), text));
            }
            if !st.new_nodes.is_empty() {
                let new = std::mem::take(&mut st.new_nodes);
                if self.cfg.recall.proactive {
                    st.hints = sync(|| {
                        self.recall
                            .proactive(&s, &new, &working, self.cfg.recall.proactive_k)
                    })?;
                    if !st.hints.is_empty() {
                        out.recalls += 1;
                        self.emit(
                            "recall",
                            json!({"proactive": true, "agent": st.agent, "items": st.hints}),
                        );
                    }
                }
            }
            let msgs = serde_json::to_string(&st.convo[convo_start..]).unwrap_or_default();
            sync(|| {
                self.graph.auto().set(
                    Label::Turn,
                    &turn_id,
                    json!({"model": resp.model, "tokens_in": resp.usage.input_tokens,
                           "tokens_out": resp.usage.output_tokens, "text": resp.text,
                           "messages_json": msgs, "context_tokens": compiled.tokens_used}),
                )
            })?;
            prev_turn = Some(turn_id);
            out.turns += 1;
            if st.finished.is_some() || st.sub_done.is_some() {
                break;
            }
        }
        Ok(out)
    }

    /// Give-up detected: record it, build the frontier for the next turn.
    fn on_giveup(&self, st: &mut State, turn: i64, det: &Detection) -> Result<()> {
        let s = st.session.clone();
        let block = sync(|| self.frontier_block(&s))?;
        tracing::info_span!(
            "folio.giveup.detected",
            session = %s,
            turn,
            agent = %st.agent,
            source = %det.source
        )
        .in_scope(|| {});
        self.emit(
            "giveup",
            json!({"turn": turn, "agent": st.agent, "source": det.source, "reason": det.reason,
                   "heuristic": det.heuristic, "frontier": block}),
        );
        st.frontier = Some(block);
        Ok(())
    }

    /// Write the run outcome: session status, Run metrics, strategy stats, verdict event.
    fn finalize(
        &self,
        st: &State,
        strategy: Strategy,
        reason: String,
        total: LoopOut,
        subagents: usize,
        started: std::time::Instant,
    ) -> Result<RunResult> {
        let mut res = RunResult {
            session: st.session.clone(),
            turns: total.turns,
            tokens_in: total.tokens_in,
            tokens_out: total.tokens_out,
            peak_context_tokens: total.peak,
            avg_context_tokens: total.context_sum / total.turns.max(1),
            giveups_detected: total.giveups,
            classifier_calls: total.classifier_calls,
            tool_calls: total.tool_calls,
            folds: total.folds,
            recalls: total.recalls,
            subagents,
            strategy: strategy.as_str().into(),
            strategy_reason: reason,
            latency_ms: started.elapsed().as_millis() as u64,
            ..Default::default()
        };
        let status = match &st.finished {
            Some((answer, claims)) => {
                res.answer = Some(answer.clone());
                res.claims = claims.clone();
                res.verified = true;
                "done"
            }
            None => {
                res.abstained = Some(format!("no verified answer within {} turns", res.turns));
                "abstained"
            }
        };
        res.reward = strategy::reward(
            res.verified,
            res.tokens_in + res.tokens_out,
            self.cfg.context.budget_tokens,
            res.turns,
            self.cfg.agents.strategy_token_penalty,
        );
        let model = self.llm.role(Role::Orchestrator).model_id().to_string();
        let s = st.session.clone();
        let metrics = serde_json::to_string(&res).unwrap_or_default();
        sync(|| {
            strategy::record(&self.graph, &model, strategy, res.verified, res.reward)?;
            self.graph.query_sync(
                "MATCH (ss:Session {id: $s}) SET ss.status = $st \
                 WITH ss MATCH (r:Run {session: $s}) WHERE r.metrics_json IS NULL SET r.metrics_json = $m, r.ended_at = $t",
                json!({"s": s, "st": status, "m": metrics, "t": folio_core::now_rfc3339()}),
            )?;
            self.graph.checkpoint()
        })?;
        self.emit("verdict", json!(res));
        Ok(res)
    }

    /// Execute one tool call; returns the (possibly folded) tool result text.
    async fn exec(
        &self,
        st: &mut State,
        call: &ToolCall,
        turn_id: &str,
        lo: &mut LoopOut,
    ) -> Result<String> {
        let span = tracing::info_span!("execute_tool", gen_ai.operation.name = "execute_tool", gen_ai.tool.name = %call.name);
        let _g = span.enter();
        let a = &call.arguments;
        let s = st.session.clone();
        let out: std::result::Result<String, String> = match call.name.as_str() {
            "search" => sync(|| self.t_search(&s, arg(a, "query"))).map_err(|e| e.to_string()),
            "read" => match sync(|| self.t_read(&s, &st.agent, arg(a, "doc_id"), turn_id)) {
                Ok((text, folded)) => {
                    if folded {
                        lo.folds += 1;
                    }
                    Ok(text)
                }
                Err(e) => Err(e.to_string()),
            },
            "recall" => {
                let k = a.get("k").and_then(Json::as_u64).unwrap_or(5).clamp(1, 12) as usize;
                match sync(|| self.recall.recall(&s, arg(a, "query"), k, Some(turn_id))) {
                    Ok(items) => {
                        let text = if items.is_empty() {
                            "Nothing found in memory.".to_string()
                        } else {
                            items
                                .iter()
                                .map(|i| format!("- {} [{}]", i.text, i.id))
                                .collect::<Vec<_>>()
                                .join("\n")
                        };
                        self.emit("recall", json!({"query": arg(a, "query"), "items": items}));
                        st.recalled = items;
                        Ok(text)
                    }
                    Err(e) => Err(e.to_string()),
                }
            }
            "add_fact" | "retract_fact" => sync(|| self.t_fact(st, &call.name, a, turn_id)),
            "add_claim" => sync(|| self.t_claim(st, a, turn_id)),
            "contradict_claim" => sync(|| self.t_contradict(&s, a)),
            "add_question" => sync(|| {
                let v = self
                    .embedder
                    .embed_one(arg(a, "text"))
                    .map_err(|e| e.to_string())?;
                let id = self
                    .graph
                    .write_sync(|tx| {
                        let q = tx.create(Label::Question, json!({"session": s, "text": arg(a, "text"), "status": "open", "embedding": v}))?;
                        tx.link((Label::Turn, turn_id), Rel::Produced, (Label::Question, &q), json!(null))?;
                        Ok::<_, folio_graph::GraphError>(q)
                    })
                    .map_err(|e| e.to_string())?;
                st.new_nodes.push(id.clone());
                Ok(format!("question {id} added"))
            }),
            "answer_question" => sync(|| {
                self.graph
                    .write_sync(|tx| {
                        tx.link(
                            (Label::Claim, arg(a, "claim_id")),
                            Rel::Answers,
                            (Label::Question, arg(a, "question_id")),
                            json!(null),
                        )?;
                        tx.set(
                            Label::Question,
                            arg(a, "question_id"),
                            json!({"status": "answered"}),
                        )
                    })
                    .map(|_| "question marked answered".to_string())
                    .map_err(|e| e.to_string())
            }),
            "add_rule" => sync(|| {
                let spec =
                    RuleSpec::from_json(&a["spec"]).map_err(|e| format!("rule rejected: {e}"))?;
                let src = a.get("source_text").and_then(Json::as_str);
                let rep = self
                    .derive
                    .add_rule(&s, spec, src, None)
                    .map_err(|e| format!("rule rejected: {e}"))?;
                self.emit("derived", json!({"changed": rep.changed}));
                Ok(format!(
                    "rule added; derived keys computed: {}",
                    self.render_keys(&s, &rep.changed)
                ))
            }),
            "derive" => sync(|| match self.derive.get(&s, arg(a, "key")) {
                Ok(Some(v)) => Ok(format!("{} = {v}", arg(a, "key"))),
                Ok(None) => Err(format!("no derived key '{}'", arg(a, "key"))),
                Err(e) => Err(e.to_string()),
            }),
            "explain" => sync(|| match self.derive.explain(&s, arg(a, "key")) {
                Ok(Some(t)) => Ok(serde_json::to_string(&t)
                    .unwrap_or_default()
                    .chars()
                    .take(4000)
                    .collect()),
                Ok(None) => Err(format!("no derived key '{}'", arg(a, "key"))),
                Err(e) => Err(e.to_string()),
            }),
            "mark_dead_end" => sync(|| {
                let target = arg(a, "target_id");
                let l = label_of(target).ok_or_else(|| format!("unknown id '{target}'"))?;
                self.folder
                    .mark_dead_end(&s, (l, target), arg(a, "reason"))
                    .map(|id| format!("dead end {id} recorded"))
                    .map_err(|e| e.to_string())
            }),
            "complete_subgoal" => {
                let r = match st.scope {
                    Scope::Sub(i) => sync(|| self.t_complete_sub(st, i, a)),
                    _ => sync(|| self.t_complete(st, a)),
                };
                if r.is_ok() {
                    lo.folds += 1;
                }
                r
            }
            "finish" if matches!(st.scope, Scope::Sub(_)) => {
                Err("sub-agents end with complete_subgoal(subgoal_id, summary)".into())
            }
            "finish" => {
                // Low confidence or hedged wording: ask the give-up classifier first.
                let conf = a.get("confidence").and_then(Json::as_f64);
                let answer = arg(a, "answer").to_string();
                let low = conf.is_some_and(|c| c < self.cfg.agents.giveup_confidence_threshold);
                let det = if low || giveup::heuristic(&answer) != giveup::Heuristic::No {
                    let d =
                        giveup::detect(&self.llm.role(Role::Classifier), &st.task, &answer, low)
                            .await;
                    if d.classifier_called {
                        lo.classifier_calls += 1;
                    }
                    Some(d)
                } else {
                    None
                };
                match det {
                    Some(d) if d.gave_up => {
                        lo.giveups += 1;
                        let turn = self.turn_counter.load(Ordering::SeqCst) - 1;
                        self.on_giveup(st, turn, &d)?;
                        Ok(format!(
                            "answer NOT accepted: it looks inconclusive ({}; {}). The Frontier section of your next \
                             context lists unread sources, open questions and unsearched entities: follow them, \
                             then finish again.",
                            d.source, d.reason
                        ))
                    }
                    _ => sync(|| self.t_finish(st, a)),
                }
            }
            other => Err(format!("unknown tool '{other}'")),
        };
        let text = match out {
            Ok(t) => t,
            Err(e) => format!("error: {e}"),
        };
        self.emit("tool", json!({"name": call.name, "args": a, "result": text.chars().take(600).collect::<String>()}));
        Ok(text)
    }

    fn render_keys(&self, s: &str, keys: &[String]) -> String {
        if keys.is_empty() {
            return "none".into();
        }
        keys.iter()
            .take(10)
            .map(|k| {
                format!(
                    "{k} = {}",
                    self.derive.get(s, k).ok().flatten().unwrap_or(Json::Null)
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn t_search(&self, s: &str, query: &str) -> folio_graph::Result<String> {
        let norm = normalize_query(query);
        let qv = self.embedder.embed_one(query)?;
        // Search memory: exact normalized or near-duplicate prior query.
        let mut prior = self.graph.query_sync(
            "MATCH (q:Query {session: $s, normalized: $n}) RETURN q.id AS id, q.text AS text LIMIT 1",
            json!({"s": s, "n": norm}),
        )?;
        if prior.is_empty() {
            let hits =
                folio_graph::search::vector_search(&self.graph, Label::Query, &qv, 1, Some(s))?;
            if let Some((id, text, score)) = hits.into_iter().next()
                && score >= self.cfg.search_memory.near_duplicate_threshold
            {
                let mut r = serde_json::Map::new();
                r.insert("id".into(), json!(id));
                r.insert("text".into(), json!(text));
                prior.push(r);
            }
        }
        if let Some(p) = prior.first() {
            let rows = self.graph.query_sync(
                "MATCH (q:Query {id: $id})-[r:RETURNED]->(d:Doc) RETURN d.id AS id, d.title AS title, r.rank AS rank ORDER BY rank",
                json!({"id": p["id"]}),
            )?;
            let list: Vec<String> = rows
                .iter()
                .map(|r| {
                    format!(
                        "- {} — {}",
                        r["id"].as_str().unwrap_or(""),
                        r["title"].as_str().unwrap_or("")
                    )
                })
                .collect();
            let block = self.frontier_block(s)?;
            return Ok(format!(
                "You already searched \"{}\". Remembered results:\n{}\nTry something new instead:\n{block}",
                p["text"].as_str().unwrap_or(""),
                list.join("\n")
            ));
        }
        let mut so = SearchOpts::new(&[Label::Doc], 6).session(s);
        so.rrf_k = self.cfg.recall.rrf_k;
        let hits = hybrid_search(&self.graph, query, &qv, &so)?;
        let dead = self.graph.query_sync(
            "MATCH (:DeadEnd {session: $s})-[:MARKED]->(d:Doc) RETURN d.id AS id",
            json!({"s": s}),
        )?;
        let dead: BTreeSet<String> = dead
            .iter()
            .filter_map(|r| r["id"].as_str().map(String::from))
            .collect();
        let hits: Vec<_> = hits.into_iter().filter(|h| !dead.contains(&h.id)).collect();
        let ids: Vec<Json> = hits
            .iter()
            .enumerate()
            .map(|(i, h)| json!({"id": h.id, "rank": i as i64}))
            .collect();
        self.graph.write_sync(|tx| {
            let q = tx.create(Label::Query, json!({"session": s, "text": query, "normalized": norm, "embedding": qv}))?;
            tx.run(
                "MATCH (q:Query {id: $q}) UNWIND $rows AS r MATCH (d:Doc {id: r.id}) CREATE (q)-[:RETURNED {rank: r.rank}]->(d)",
                json!({"q": q, "rows": ids}),
            )?;
            Ok::<_, folio_graph::GraphError>(())
        })?;
        if hits.is_empty() {
            return Ok("No documents found.".into());
        }
        let mut out = String::new();
        for h in &hits {
            let row = self.graph.query_sync(
                "MATCH (d:Doc {id: $id}) RETURN d.title AS t, d.text AS x",
                json!({"id": h.id}),
            )?;
            let (t, x) = row
                .first()
                .map(|r| {
                    (
                        r["t"].as_str().unwrap_or("").to_string(),
                        r["x"].as_str().unwrap_or("").to_string(),
                    )
                })
                .unwrap_or_default();
            out.push_str(&format!("- {} — {} — {}\n", h.id, t, head_summary(&x, 160)));
        }
        Ok(out)
    }

    /// Read a document. Each document is read once per session: a later read (by this agent or
    /// another sub-agent) returns what was filed from it instead of the text. Returns
    /// `(text, folded)`.
    fn t_read(
        &self,
        s: &str,
        agent: &str,
        doc_id: &str,
        turn_id: &str,
    ) -> folio_graph::Result<(String, bool)> {
        let rows = self.graph.query_sync(
            "MATCH (d:Doc {id: $id, session: $s}) RETURN d.title AS title, d.text AS text, \
             EXISTS { MATCH (:DeadEnd)-[:MARKED]->(d) } AS dead",
            json!({"id": doc_id, "s": s}),
        )?;
        let Some(r) = rows.first() else {
            return Ok((
                format!("error: no document '{doc_id}' (use ids from search results)"),
                false,
            ));
        };
        let title = r["title"].as_str().unwrap_or("");
        let text = r["text"].as_str().unwrap_or("");
        let before = self.graph.query_sync(
            "MATCH (t:Turn {session: $s})-[:READ]->(d:Doc {id: $id}) \
             RETURN coalesce(t.agent, 'orchestrator') AS agent, t.index AS idx ORDER BY idx LIMIT 1",
            json!({"id": doc_id, "s": s}),
        )?;
        if let Some(b) = before.first() {
            let who = match b["agent"].as_str().unwrap_or("orchestrator") {
                a if a == agent => "you".to_string(),
                "orchestrator" => "the orchestrator".to_string(),
                a => format!("sub-agent {a}"),
            };
            let quotes = self.graph.query_sync(
                "MATCH (c:Claim)-[:SUPPORTED_BY]->(e:Evidence)-[:FROM]->(:Doc {id: $id}) \
                 RETURN c.id AS id, c.text AS text, e.quote AS q ORDER BY c.created_at LIMIT 8",
                json!({"id": doc_id}),
            )?;
            let mut out = format!(
                "\"{title}\" ({doc_id}) was already read by {who} (turn {}); it is not read again.\n\
                 Summary: {}\n",
                b["idx"].as_i64().unwrap_or(0),
                head_summary(text, 700)
            );
            if quotes.is_empty() {
                out.push_str(
                    "No claims cite it yet. recall(query) brings back what was filed from it.",
                );
            } else {
                out.push_str("Claims already citing it:\n");
                for q in &quotes {
                    out.push_str(&format!(
                        "- {} [{}] quote: \"{}\"\n",
                        q["text"].as_str().unwrap_or(""),
                        q["id"].as_str().unwrap_or(""),
                        q["q"].as_str().unwrap_or("")
                    ));
                }
            }
            self.emit(
                "read_skipped",
                json!({"doc": doc_id, "agent": agent, "first_reader": b["agent"]}),
            );
            return Ok((out, false));
        }
        self.graph.auto().merge_link(
            (Label::Turn, turn_id),
            Rel::Read,
            (Label::Doc, doc_id),
            json!(null),
        )?;
        let full = format!("# {title} ({doc_id})\n{text}");
        let max = self.cfg.fold.max_inline_tokens;
        let head = head_summary(text, max.saturating_sub(120) * 4);
        let folded =
            self.folder
                .maybe_fold(s, Some(turn_id), "document", title, &full, Some(&head))?;
        let did_fold = folded.artifact_id.is_some();
        if let Some(id) = &folded.artifact_id {
            self.emit("fold", json!({"artifact": id, "doc": doc_id, "agent": agent, "tokens_before": folded.tokens_before, "tokens_after": folded.tokens_after}));
        }
        let mut out = folded.inline;
        if r["dead"].as_bool() == Some(true) {
            out.push_str("\n(note: this document was marked a dead end earlier)");
        }
        Ok((out, did_fold))
    }

    fn t_fact(
        &self,
        st: &mut State,
        name: &str,
        a: &Json,
        turn_id: &str,
    ) -> std::result::Result<String, String> {
        let s = st.session.clone();
        let obj = a
            .get("object")
            .and_then(Json::as_str)
            .filter(|x| !x.is_empty())
            .map(String::from);
        let op = if name == "retract_fact" {
            FactOp::Retract(folio_derive::Retraction {
                subject: arg(a, "subject").into(),
                predicate: arg(a, "predicate").into(),
                object: obj,
                ..Default::default()
            })
        } else {
            FactOp::Assert(NewFact {
                subject: arg(a, "subject").into(),
                predicate: arg(a, "predicate").into(),
                object: obj,
                value_num: a.get("value_num").and_then(Json::as_f64),
                entity_type: a
                    .get("entity_type")
                    .and_then(Json::as_str)
                    .map(String::from),
                functional: a.get("functional").and_then(Json::as_bool).unwrap_or(false),
                ..Default::default()
            })
        };
        if arg(a, "subject").is_empty() || arg(a, "predicate").is_empty() {
            return Err("subject and predicate are required".into());
        }
        let rep = self.derive.apply(&s, &[op]).map_err(|e| e.to_string())?;
        let subject = arg(a, "subject");
        let ty = a
            .get("entity_type")
            .and_then(Json::as_str)
            .unwrap_or("Thing");
        let v = self
            .embedder
            .embed_one(subject)
            .map_err(|e| e.to_string())?;
        self.graph
            .query_sync(
                "MERGE (e:Entity {session: $s, name: $n}) ON CREATE SET e.id = $id, e.type = $t, e.text = $n, \
                 e.embedding = $v, e.created_at = $at \
                 WITH e UNWIND $facts AS fid MATCH (f:Fact {id: fid}) MERGE (f)-[:ABOUT]->(e) \
                 WITH f MATCH (t:Turn {id: $turn}) MERGE (t)-[:PRODUCED]->(f)",
                json!({"s": s, "n": subject, "id": folio_core::new_id("ent"), "t": ty, "v": v,
                       "at": folio_core::now_rfc3339(), "facts": rep.facts, "turn": turn_id}),
            )
            .map_err(|e| e.to_string())?;
        st.new_nodes.extend(rep.facts.iter().cloned());
        if !rep.changed.is_empty() {
            self.emit("derived", json!({"changed": rep.changed}));
        }
        Ok(format!(
            "{} recorded ({} superseded). Derived updates: {}",
            rep.facts.join(", "),
            rep.superseded,
            self.render_keys(&s, &rep.changed)
        ))
    }

    fn t_claim(
        &self,
        st: &mut State,
        a: &Json,
        turn_id: &str,
    ) -> std::result::Result<String, String> {
        let s = st.session.clone();
        let text = arg(a, "text");
        if text.is_empty() {
            return Err("text is required".into());
        }
        let ev: Vec<(String, String)> = a["evidence"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| (arg(e, "doc_id").to_string(), arg(e, "quote").to_string()))
            .collect();
        let mut checked = Vec::new();
        for (doc, quote) in &ev {
            let rows = self
                .graph
                .query_sync(
                    "MATCH (d:Doc {id: $id}) RETURN d.text AS t",
                    json!({"id": doc}),
                )
                .map_err(|e| e.to_string())?;
            let ok = rows
                .first()
                .and_then(|r| r["t"].as_str())
                .is_some_and(|t| !quote.trim().is_empty() && norm_ws(t).contains(&norm_ws(quote)));
            checked.push((doc.clone(), quote.clone(), ok, !rows.is_empty()));
        }
        let v = self.embedder.embed_one(text).map_err(|e| e.to_string())?;
        let conf = a.get("confidence").and_then(Json::as_f64).unwrap_or(0.8);
        let id = self
            .graph
            .write_sync(|tx| {
                let c = tx.create(Label::Claim, json!({"session": s, "text": text, "confidence": conf, "status": "unverified", "embedding": v}))?;
                tx.link((Label::Turn, turn_id), Rel::Produced, (Label::Claim, &c), json!(null))?;
                for (doc, quote, ok, exists) in &checked {
                    let e = tx.create(Label::Evidence, json!({"session": s, "quote": quote, "location": doc, "verified": ok}))?;
                    tx.link((Label::Claim, &c), Rel::SupportedBy, (Label::Evidence, &e), json!(null))?;
                    if *exists {
                        tx.link((Label::Evidence, &e), Rel::From, (Label::Doc, doc), json!(null))?;
                    }
                }
                tx.run(
                    "MATCH (c:Claim {id: $c}) MATCH (e:Entity {session: $s}) WHERE size(e.name) > 2 AND toLower($text) CONTAINS toLower(e.name) \
                     MERGE (c)-[:ABOUT]->(e)",
                    json!({"c": c, "s": s, "text": text}),
                )?;
                Ok::<_, folio_graph::GraphError>(c)
            })
            .map_err(|e| e.to_string())?;
        st.new_nodes.push(id.clone());
        let bad: Vec<String> = checked
            .iter()
            .filter(|c| !c.2)
            .map(|c| format!("quote not found in {}", c.0))
            .collect();
        Ok(if bad.is_empty() && !checked.is_empty() {
            format!(
                "claim {id} recorded with {} verified quote(s)",
                checked.len()
            )
        } else if checked.is_empty() {
            format!("claim {id} recorded WITHOUT evidence — it cannot support a final answer")
        } else {
            format!(
                "claim {id} recorded; problems: {} — copy quotes exactly",
                bad.join("; ")
            )
        })
    }

    fn t_contradict(&self, s: &str, a: &Json) -> std::result::Result<String, String> {
        let (claim, doc, quote) = (arg(a, "claim_id"), arg(a, "doc_id"), arg(a, "quote"));
        self.graph
            .write_sync(|tx| {
                let e = tx.create(
                    Label::Evidence,
                    json!({"session": s, "quote": quote, "location": doc, "verified": true}),
                )?;
                tx.link(
                    (Label::Claim, claim),
                    Rel::ContradictedBy,
                    (Label::Evidence, &e),
                    json!(null),
                )?;
                tx.link(
                    (Label::Evidence, &e),
                    Rel::From,
                    (Label::Doc, doc),
                    json!(null),
                )?;
                tx.set(Label::Claim, claim, json!({"status": "contested"}))?;
                Ok::<_, folio_graph::GraphError>(e)
            })
            .map(|e| format!("contradiction {e} recorded; claim {claim} is contested"))
            .map_err(|e| e.to_string())
    }

    fn t_complete(&self, st: &mut State, a: &Json) -> std::result::Result<String, String> {
        let id = arg(a, "subgoal_id");
        let Some(pos) = st.subgoals.iter().position(|(sid, _)| sid == id) else {
            return Err(format!("unknown subgoal '{id}'"));
        };
        let transcript = transcript_of(&st.convo[st.subgoal_start..]);
        let art = self
            .folder
            .collapse_subgoal(&st.session, id, arg(a, "summary"), &transcript)
            .map_err(|e| e.to_string())?;
        self.emit(
            "fold",
            json!({"subgoal": id, "artifact": art, "tokens_before": est_tokens(&transcript)}),
        );
        st.subgoal_start = st.convo.len();
        let next = (0..st.subgoals.len())
            .map(|i| (pos + 1 + i) % st.subgoals.len())
            .find(|&i| {
                let rows = self
                    .graph
                    .query_sync(
                        "MATCH (s:Subgoal {id: $id}) RETURN s.status AS st",
                        json!({"id": st.subgoals[i].0}),
                    )
                    .unwrap_or_default();
                rows.first().and_then(|r| r["st"].as_str()) != Some("done")
            });
        st.active = next;
        if let Some(i) = next {
            self.graph
                .auto()
                .set(
                    Label::Subgoal,
                    &st.subgoals[i].0,
                    json!({"status": "active"}),
                )
                .map_err(|e| e.to_string())?;
            Ok(format!(
                "subgoal done (result filed as {art}). Next subgoal: {} ({})",
                st.subgoals[i].1, st.subgoals[i].0
            ))
        } else {
            Ok(format!(
                "subgoal done (result filed as {art}). All subgoals are done: call finish."
            ))
        }
    }

    /// A sub-agent closes its own subgoal: its whole conversation becomes one `RESULT_OF`
    /// artifact with the summary, and the loop ends.
    fn t_complete_sub(
        &self,
        st: &mut State,
        i: usize,
        a: &Json,
    ) -> std::result::Result<String, String> {
        let own = st.subgoals[i].0.clone();
        let id = arg(a, "subgoal_id");
        if !id.is_empty() && id != own {
            return Err(format!(
                "you can only complete your own subgoal ({own}); '{id}' belongs to another sub-agent"
            ));
        }
        let summary = arg(a, "summary").to_string();
        if summary.trim().is_empty() {
            return Err("a summary of your findings is required".into());
        }
        let transcript = transcript_of(&st.convo);
        let art = self
            .folder
            .collapse_subgoal(&st.session, &own, &summary, &transcript)
            .map_err(|e| e.to_string())?;
        self.emit(
            "fold",
            json!({"subgoal": own, "agent": own, "artifact": art, "tokens_before": est_tokens(&transcript)}),
        );
        st.sub_done = Some(summary);
        Ok(format!("subgoal {own} done; result filed as {art}."))
    }

    fn t_finish(&self, st: &mut State, a: &Json) -> std::result::Result<String, String> {
        let answer = arg(a, "answer").to_string();
        let claims: Vec<String> = a["claim_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c.as_str().map(String::from))
            .collect();
        let (ok, issues) = self
            .verify(&st.session, &claims)
            .map_err(|e| e.to_string())?;
        self.emit(
            "verify",
            json!({"ok": ok, "issues": issues, "claims": claims}),
        );
        if ok {
            st.finished = Some((answer, claims));
            Ok("answer accepted (verified)".into())
        } else {
            Ok(format!(
                "answer NOT accepted. Fix these and call finish again:\n- {}",
                issues.join("\n- ")
            ))
        }
    }

    /// Every cited claim needs verified quoted evidence from a source and no contradiction.
    pub fn verify(
        &self,
        session: &str,
        claim_ids: &[String],
    ) -> folio_graph::Result<(bool, Vec<String>)> {
        let span = tracing::info_span!(
            "folio.verify",
            session,
            claims = claim_ids.len(),
            ok = tracing::field::Empty
        );
        let _g = span.enter();
        let mut issues = Vec::new();
        if claim_ids.is_empty() {
            issues.push("cite at least one claim id that supports the answer".into());
        }
        for c in claim_ids {
            let rows = self.graph.query_sync(
                "MATCH (c:Claim {id: $id, session: $s}) \
                 RETURN COUNT { MATCH (c)-[:SUPPORTED_BY]->(e:Evidence)-[:FROM]->() WHERE e.verified = true } AS sup, \
                 COUNT { MATCH (c)-[:CONTRADICTED_BY]->(:Evidence) } AS con",
                json!({"id": c, "s": session}),
            )?;
            let Some(r) = rows.first() else {
                issues.push(format!("{c}: no such claim"));
                continue;
            };
            let (sup, con) = (
                r["sup"].as_i64().unwrap_or(0),
                r["con"].as_i64().unwrap_or(0),
            );
            let status = if con > 0 {
                issues.push(format!("{c}: contradicted by evidence"));
                "contested"
            } else if sup == 0 {
                issues.push(format!("{c}: no verified quoted evidence"));
                "unsupported"
            } else {
                "supported"
            };
            self.graph
                .auto()
                .set(Label::Claim, c, json!({"status": status}))?;
        }
        let ok = issues.is_empty();
        span.record("ok", ok);
        Ok((ok, issues))
    }

    /// Frontier for the give-up detector / search memory: open questions, sources returned but
    /// never read, entities never searched, corpus docs never returned.
    fn frontier_block(&self, s: &str) -> folio_graph::Result<String> {
        let p = json!({"s": s});
        let qs = self.graph.query_sync(
            "MATCH (q:Question {session: $s}) WHERE q.status = 'open' RETURN q.id AS id, q.text AS t LIMIT 5",
            p.clone(),
        )?;
        let unread = self.graph.query_sync(
            "MATCH (:Query {session: $s})-[:RETURNED]->(d:Doc) \
             WHERE NOT EXISTS { MATCH (:Turn)-[:READ]->(d) } AND NOT EXISTS { MATCH (:DeadEnd)-[:MARKED]->(d) } \
             RETURN DISTINCT d.id AS id, d.title AS t LIMIT 5",
            p.clone(),
        )?;
        let untouched = self.graph.query_sync(
            "MATCH (d:Doc {session: $s}) WHERE NOT EXISTS { MATCH (:Query)-[:RETURNED]->(d) } \
             AND NOT EXISTS { MATCH (:Turn)-[:READ]->(d) } RETURN d.id AS id, d.title AS t ORDER BY id LIMIT 5",
            p.clone(),
        )?;
        let ents = self.graph.query_sync(
            "MATCH (e:Entity {session: $s}) RETURN e.name AS n LIMIT 60",
            p.clone(),
        )?;
        let queries = self
            .graph
            .query_sync("MATCH (q:Query {session: $s}) RETURN q.text AS t", p)?;
        let qtext: String = queries
            .iter()
            .filter_map(|r| r["t"].as_str())
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let unsearched: Vec<&str> = ents
            .iter()
            .filter_map(|r| r["n"].as_str())
            .filter(|n| !qtext.contains(&n.to_lowercase()))
            .take(5)
            .collect();
        let mut out = String::new();
        let line = |rows: &[folio_graph::Row]| {
            rows.iter()
                .map(|r| {
                    format!(
                        "{} ({})",
                        r["t"].as_str().unwrap_or(""),
                        r["id"].as_str().unwrap_or("")
                    )
                })
                .collect::<Vec<_>>()
                .join("; ")
        };
        if !qs.is_empty() {
            out.push_str(&format!("Open questions: {}\n", line(&qs)));
        }
        if !unread.is_empty() {
            out.push_str(&format!(
                "Returned by searches but never read: {}\n",
                line(&unread)
            ));
        }
        if !untouched.is_empty() {
            out.push_str(&format!(
                "Documents no search has surfaced yet: {}\n",
                line(&untouched)
            ));
        }
        if !unsearched.is_empty() {
            out.push_str(&format!(
                "Entities you have not searched for: {}\n",
                unsearched.join(", ")
            ));
        }
        if out.is_empty() {
            out.push_str("No unexplored leads recorded; try different search terms.\n");
        }
        Ok(out)
    }
}

/// Plain-text transcript of messages (filed as a subgoal's result artifact).
fn transcript_of(msgs: &[Message]) -> String {
    msgs.iter()
        .map(|m| {
            let calls: Vec<String> = m
                .tool_calls
                .iter()
                .map(|c| format!("{}({})", c.name, c.arguments))
                .collect();
            if calls.is_empty() {
                format!("[{:?}] {}", m.role, m.content)
            } else {
                format!("[{:?}] {} {}", m.role, m.content, calls.join(" "))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// One human-readable line for an agent event (CLI progress, job logs). `None` = not worth a line.
pub fn describe_event(kind: &str, p: &Json) -> Option<String> {
    let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
    Some(match kind {
        "plan" => format!(
            "plan: {} subgoals",
            p["subgoals"].as_array().map_or(0, |a| a.len())
        ),
        "strategy" => format!("strategy: {} ({})", s("strategy"), s("reason")),
        "subagent_start" => format!("sub-agent {} started: {}", s("subgoal"), s("text")),
        "subagent_done" => format!(
            "sub-agent {} {} after {} turns: {}",
            s("subgoal"),
            s("status"),
            p["turns"],
            s("summary").chars().take(160).collect::<String>()
        ),
        "turn" => format!(
            "turn {} [{}] context {} tokens",
            p["index"],
            s("agent"),
            p["tokens_used"]
        ),
        "tool" => format!(
            "  {}({}) -> {}",
            s("name"),
            p["args"].to_string().chars().take(120).collect::<String>(),
            s("result").lines().next().unwrap_or("")
        ),
        "fold" => format!("  filed {} tokens as {}", p["tokens_before"], s("artifact")),
        "read_skipped" => format!(
            "  {} already read by {}; not re-read",
            s("doc"),
            p["first_reader"]
        ),
        "giveup" => format!(
            "  give-up detected ({}): {} -> frontier injected",
            s("source"),
            s("reason")
        ),
        "verify" => format!("  verify: ok={} {}", p["ok"], p["issues"]),
        "resume" => format!("resumed at turn {} ({})", p["from_turn"], p["strategy"]),
        "verdict" => {
            if p["verified"].as_bool() == Some(true) {
                format!(
                    "done (verified): {}",
                    s("answer").chars().take(200).collect::<String>()
                )
            } else {
                format!("stopped without a verified answer: {}", s("abstained"))
            }
        }
        _ => return None,
    })
}
