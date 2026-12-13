//! The bundled demo (SPEC §13): load the synthetic corpus, ingest the event history, answer the
//! memory questions, and run the long task with the agent.
//!
//! - **Record** (`folio demo --record`, needs a key): calls go live and are stored in
//!   `demo/replay/`; calls already stored are served from it, so a rate limit or crash loses
//!   nothing: re-run and it continues where it stopped.
//! - **Replay** (the website's "Run demo" button, no key): every call is served from
//!   `demo/replay/`.
//!
//! Replay works because the demo runs with deterministic ids and clock and a pinned config
//! (`demo/demo.toml`), so every prompt is byte-identical to the recorded one.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use folio_core::{Config, ReplayMode};
use folio_llm::Llm;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use crate::memory::{AskOpts, EventIn, IngestOpts, IngestReport, Memory};
use crate::strategy::{Strategy, StrategyChoice};
use crate::{Agent, AgentError, Result, RunOpts, RunResult};

/// Deterministic clock start for the demo.
const DEMO_EPOCH: &str = "2026-06-01T08:00:00.000Z";

#[derive(Debug, Clone)]
pub struct DemoOpts {
    /// The `demo/` directory (scenario, corpus, tasks.json, demo.toml, replay/).
    pub dir: PathBuf,
    pub record: bool,
    /// Skip the long agent task (memory part only).
    pub skip_agent: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Question {
    pub id: String,
    pub question: String,
    pub expected: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub as_of: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LongTask {
    pub task: String,
    #[serde(default)]
    pub strategy: Option<String>,
    #[serde(default)]
    pub max_turns: Option<usize>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Tasks {
    pub session: String,
    pub memory_questions: Vec<Question>,
    pub long_task: LongTask,
}

#[derive(Debug, Clone, Serialize)]
pub struct QuestionResult {
    pub id: String,
    pub question: String,
    pub expected: String,
    pub answer: String,
    pub correct: bool,
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DemoReport {
    pub session: String,
    pub mode: String,
    pub docs: usize,
    pub ingest: IngestReport,
    pub questions: Vec<QuestionResult>,
    pub correct: usize,
    pub run: Option<RunResult>,
    pub replay_hits: u64,
    pub replay_misses: u64,
}

pub fn load_tasks(dir: &Path) -> Result<Tasks> {
    let p = dir.join("tasks.json");
    let text = std::fs::read_to_string(&p)
        .map_err(|e| AgentError::BadOutput(format!("{}: {e}", p.display())))?;
    serde_json::from_str(&text).map_err(|e| AgentError::BadOutput(format!("{}: {e}", p.display())))
}

/// The pinned demo config: `demo/demo.toml` over the defaults, with this machine's storage,
/// embeddings and trace settings (they don't change prompts).
pub fn demo_config(dir: &Path, base: &Config) -> Result<Config> {
    let p = dir.join("demo.toml");
    let mut cfg = match std::fs::read_to_string(&p) {
        Ok(t) => Config::from_toml_str(&t)
            .map_err(|e| AgentError::BadOutput(format!("{}: {e}", p.display())))?,
        Err(_) => Config::default(),
    };
    cfg.storage = base.storage.clone();
    cfg.embeddings = base.embeddings.clone();
    cfg.obs = base.obs.clone();
    cfg.http = base.http.clone();
    cfg.llm = base.llm.clone();
    cfg.replay.demo_dir = dir.join("replay");
    Ok(cfg)
}

fn norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '.' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Loose answer check: every token of the expected answer appears in the answer (numbers must
/// match exactly; yes/no also accept true/false).
pub fn answer_matches(expected: &str, answer: &str) -> bool {
    let a = norm(answer);
    // Sentence-final periods are kept by `norm` (for decimals); drop them from words.
    let words: Vec<&str> = a.split(' ').map(|w| w.trim_end_matches('.')).collect();
    let e = norm(expected);
    e.split(' ').filter(|t| !t.is_empty()).all(|t| {
        let alt: &[&str] = match t {
            "yes" => &["yes", "true"],
            "no" => &["no", "not", "false"],
            _ => &[],
        };
        words.contains(&t)
            || alt.iter().any(|x| words.contains(x))
            || (t.parse::<f64>().is_ok()
                && words
                    .iter()
                    .any(|w| w.trim_end_matches('.').parse::<f64>().ok() == t.parse::<f64>().ok()))
    })
}

/// Run the demo against `base`'s store. `progress(stage, data)` reports each step.
pub async fn run_demo(
    base: &Memory,
    opts: &DemoOpts,
    progress: &(dyn Fn(&str, Json) + Send + Sync),
) -> Result<DemoReport> {
    let tasks = load_tasks(&opts.dir)?;
    let session = tasks.session.clone();
    let cfg = demo_config(&opts.dir, &base.cfg())?;
    let mode = if opts.record {
        ReplayMode::Auto
    } else {
        ReplayMode::Replay
    };
    let llm = Arc::new(Llm::from_config(
        &cfg,
        Some((mode, opts.dir.join("replay"))),
    )?);
    let stats = llm.replay_stats.clone();
    let mem = Memory::new(
        Arc::new(cfg.clone()),
        base.graph.clone(),
        base.embedder.clone(),
        llm.clone(),
    )
    .with_bus(base.bus.clone());

    let _det = folio_core::det::scoped(DEMO_EPOCH);
    progress(
        "reset",
        json!({"message": format!("clearing session '{session}'")}),
    );
    mem.reset(&session).await?;
    mem.ensure_session(&session).await?;
    mem.graph
        .query(
            "MATCH (s:Session {id: $s}) SET s.title = 'Demo: Larkspur Labs offsite', s.mode = 'demo'",
            json!({"s": session}),
        )
        .await?;

    progress(
        "corpus",
        json!({"message": "loading the synthetic document corpus"}),
    );
    let (g, e, s2, cdir) = (
        mem.graph.clone(),
        mem.embedder.clone(),
        session.clone(),
        opts.dir.join("corpus"),
    );
    let docs = tokio::task::spawn_blocking(move || crate::corpus::load(&g, &e, &s2, &cdir))
        .await
        .map_err(|e| AgentError::BadOutput(format!("corpus task: {e}")))??;

    let ev_path = opts.dir.join("scenario").join("events.jsonl");
    let text = std::fs::read_to_string(&ev_path)
        .map_err(|e| AgentError::BadOutput(format!("{}: {e}", ev_path.display())))?;
    let events: Vec<EventIn> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(serde_json::from_str)
        .collect::<std::result::Result<_, _>>()
        .map_err(|e| AgentError::BadOutput(format!("{}: {e}", ev_path.display())))?;
    progress(
        "ingest",
        json!({"message": format!("ingesting {} events (facts and rules are extracted in batches)", events.len())}),
    );
    let ingest = mem.ingest(&session, events, &IngestOpts::default()).await?;

    let mut questions = Vec::new();
    let n = tasks.memory_questions.len();
    for (i, q) in tasks.memory_questions.iter().enumerate() {
        progress(
            "question",
            json!({"message": format!("question {}/{n}: {}", i + 1, q.question), "index": i}),
        );
        let ans = mem
            .ask(
                &session,
                &q.question,
                &AskOpts {
                    as_of: q.as_of.clone(),
                    ..Default::default()
                },
            )
            .await?;
        let correct = answer_matches(&q.expected, &ans.answer);
        progress(
            "answer",
            json!({"id": q.id, "question": q.question, "expected": q.expected, "answer": ans.answer,
                   "correct": correct}),
        );
        questions.push(QuestionResult {
            id: q.id.clone(),
            question: q.question.clone(),
            expected: q.expected.clone(),
            answer: ans.answer,
            correct,
            kind: q.kind.clone(),
        });
    }

    let run = if opts.skip_agent {
        None
    } else {
        progress(
            "agent",
            json!({"message": "running the long task with the agent"}),
        );
        let strategy = tasks
            .long_task
            .strategy
            .as_deref()
            .and_then(Strategy::parse)
            .unwrap_or(Strategy::Isolate);
        let agent = Agent::new(&mem);
        let ro = RunOpts {
            max_turns: tasks.long_task.max_turns.unwrap_or(cfg.agents.max_turns),
            strategy: StrategyChoice::Fixed(strategy),
        };
        Some(agent.run(&session, &tasks.long_task.task, &ro).await?)
    };

    let correct = questions.iter().filter(|q| q.correct).count();
    let report = DemoReport {
        session: session.clone(),
        mode: if opts.record { "record" } else { "replay" }.into(),
        docs,
        ingest,
        questions,
        correct,
        run,
        replay_hits: stats.hits.load(Ordering::Relaxed),
        replay_misses: stats.misses.load(Ordering::Relaxed),
    };
    let rep_json = serde_json::to_string(&report).unwrap_or_default();
    mem.graph
        .query(
            "CREATE (r:Run {id: $id, session: $s, kind: 'demo', started_at: $t, ended_at: $t, metrics_json: $m})",
            json!({"id": folio_core::new_id("run"), "s": session, "t": folio_core::now_rfc3339(), "m": rep_json}),
        )
        .await?;
    mem.graph.checkpoint()?;
    Ok(report)
}
