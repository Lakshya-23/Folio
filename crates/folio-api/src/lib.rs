//! HTTP API (axum) behind the website: sessions, background jobs (ingest, ask, agent runs,
//! demo, recompute, verify), live events over SSE, settings and `.env` reload, status, derive
//! (rules, facts, explain), read-only Cypher, exports, benchmark results, traces, the memory API
//! used by the benchmark adapter, and MCP at `/mcp`.

pub mod export;
pub mod jobs;
pub mod settings;
pub mod status;

use std::convert::Infallible;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use folio_agents::{
    Agent, AskOpts, EventIn, IngestOpts, Memory, RunOpts, StrategyChoice, describe_event,
};
use folio_core::{Config, ReplayMode};
use futures::Stream;
use serde::Deserialize;
use serde_json::{Value as Val, json};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tower_http::cors::CorsLayer;

use crate::jobs::{Busy, JobCtx, Jobs};

/// CLI flags that override the config (re-applied when settings change).
#[derive(Clone, Default)]
pub struct Overrides {
    pub db: Option<PathBuf>,
    pub replay: Option<ReplayMode>,
}

#[derive(Clone)]
pub struct AppState {
    pub memory: Arc<Memory>,
    pub jobs: Jobs,
    pub obs: folio_obs::ObsStatus,
    pub config_path: PathBuf,
    pub overrides: Overrides,
    /// Settings changed that only apply after a restart.
    pub restart: Arc<Mutex<Vec<String>>>,
    pub demo_dir: PathBuf,
    /// Where exported sessions go for the Replay page.
    pub sessions_dir: PathBuf,
    pub bench_dir: PathBuf,
}

impl AppState {
    pub fn new(memory: Arc<Memory>) -> Self {
        let jobs = Jobs::new(memory.bus.clone());
        Self {
            memory,
            jobs,
            obs: folio_obs::ObsStatus {
                trace_file: None,
                langsmith: None,
                warning: None,
            },
            config_path: "folio.toml".into(),
            overrides: Overrides::default(),
            restart: Arc::new(Mutex::new(Vec::new())),
            demo_dir: "demo".into(),
            sessions_dir: "public/sessions".into(),
            bench_dir: "bench/results".into(),
        }
    }

    pub fn with_obs(mut self, obs: folio_obs::ObsStatus) -> Self {
        self.obs = obs;
        self
    }

    pub fn with_config(mut self, path: PathBuf, overrides: Overrides) -> Self {
        self.config_path = path;
        self.overrides = overrides;
        self
    }

    fn apply_overrides(&self, mut cfg: Config) -> Config {
        if let Some(db) = &self.overrides.db {
            cfg.storage.db = db.clone();
        }
        if let Some(r) = self.overrides.replay {
            cfg.replay.mode = r;
        }
        cfg
    }

    fn restart_list(&self) -> Vec<String> {
        self.restart.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

impl<E: std::fmt::Display> From<E> for ApiError {
    fn from(e: E) -> Self {
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    }
}

fn bad(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg.into())
}

fn not_found(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::NOT_FOUND, msg.into())
}

fn busy(b: Busy) -> ApiError {
    ApiError(StatusCode::CONFLICT, b.0)
}

type ApiResult = Result<Json<Val>, ApiError>;

pub fn router(state: AppState) -> Router {
    let mcp = folio_mcp::http_service(state.memory.clone());
    Router::new()
        .route("/health", get(health))
        .route("/v1/health", get(health))
        .route("/v1/status", get(status_handler))
        .route("/v1/env/reload", post(env_reload))
        .route("/v1/config", get(config_get).put(config_put))
        .route("/v1/models/{provider}", get(models))
        .route("/v1/query", post(cypher))
        .route("/v1/stream", get(stream_all))
        .route("/v1/jobs", get(jobs_list))
        .route("/v1/jobs/{id}", get(job_get))
        .route("/v1/jobs/{id}/cancel", post(job_cancel))
        .route("/v1/strategies", get(strategies))
        .route("/v1/bench", get(bench))
        .route("/v1/traces", get(traces))
        .route("/v1/demo", get(demo_get).post(demo_run))
        .route("/v1/corpora", get(corpora))
        .route("/v1/sessions", get(list_sessions).post(create_session))
        .route("/v1/sessions/{id}", get(get_session).delete(delete_session))
        .route("/v1/sessions/{id}/stream", get(stream_session))
        .route("/v1/sessions/{id}/turns", get(turns))
        .route("/v1/sessions/{id}/agents", get(agents))
        .route("/v1/sessions/{id}/graph", get(session_graph))
        .route("/v1/sessions/{id}/context", post(compile_context))
        .route("/v1/sessions/{id}/context/{turn}", get(context))
        .route("/v1/sessions/{id}/recall", post(recall))
        .route("/v1/sessions/{id}/corpus", post(corpus_load))
        .route("/v1/sessions/{id}/run", post(run_session))
        .route("/v1/sessions/{id}/resume", post(resume_session))
        .route("/v1/sessions/{id}/stop", post(stop_session))
        .route("/v1/sessions/{id}/ingest", post(ingest_job))
        .route("/v1/sessions/{id}/ask", post(ask_job))
        .route("/v1/sessions/{id}/rules", get(rules_list).post(rule_put))
        .route("/v1/sessions/{id}/rules/{name}", delete(rule_delete))
        .route("/v1/sessions/{id}/facts", get(facts_list).post(facts_apply))
        .route("/v1/sessions/{id}/verify", post(verify_job))
        .route("/v1/sessions/{id}/recompute", post(recompute_job))
        .route("/v1/sessions/{id}/export", get(export_handler))
        .route("/v1/sessions/{id}/export.rl", get(export_rl))
        .route("/v1/sessions/{id}/publish", post(publish_session))
        .route("/v1/runs/{id}/metrics", get(run_metrics))
        .route("/v1/memory/{ns}/ingest", post(ingest))
        .route("/v1/memory/{ns}/query", post(query))
        .route("/v1/memory/{ns}/reset", post(reset))
        .route("/v1/memory/{ns}/build", post(build))
        .route("/v1/memory/{ns}/retrieve", post(retrieve))
        .route("/v1/derived/{session}", get(derived_list))
        .route("/v1/derived/{session}/{key}/explain", get(explain))
        .nest_service("/mcp", mcp)
        .layer(CorsLayer::permissive())
        .with_state(state)
}

/// Bind and serve until Ctrl-C. Rate-limit state is forwarded onto the live event bus.
pub async fn serve(state: AppState, addr: &str) -> std::io::Result<()> {
    let bus = state.memory.bus.clone();
    tokio::spawn(async move {
        let mut rx = folio_llm::ratelimit::subscribe();
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let _ = bus.send(json!({"kind": "ratelimit", "session": null, "data": ev,
                                            "at": folio_core::now_rfc3339()}));
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    });
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("folio serve: listening on http://{addr}");
    axum::serve(listener, router(state))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}

async fn health() -> Json<Val> {
    Json(json!({"ok": true, "version": env!("CARGO_PKG_VERSION")}))
}

/// Run graph work on the blocking pool.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e))
}

fn trunc(s: &str, n: usize) -> String {
    let t: String = s.chars().take(n).collect();
    if s.chars().count() > n {
        format!("{t}…")
    } else {
        t
    }
}

// ----- status, settings, env ----------------------------------------------------------------

async fn status_handler(State(s): State<AppState>) -> ApiResult {
    let (g, cfg, obs, restart) = (
        s.memory.graph.clone(),
        s.memory.cfg(),
        s.obs.clone(),
        s.restart_list(),
    );
    let mut v = blocking(move || Ok(status::status(&g, &cfg, &obs, &restart))).await?;
    let running = s
        .jobs
        .list()
        .into_iter()
        .filter(|j| j.status == "running")
        .count();
    v["jobs_running"] = json!(running);
    Ok(Json(v))
}

async fn env_reload(State(s): State<AppState>) -> ApiResult {
    let n = folio_core::keys::reload();
    let cfg = Config::load(&s.config_path).map_err(|e| bad(e.to_string()))?;
    let cfg = s.apply_overrides(cfg);
    s.memory.set_config(cfg.clone())?;
    s.memory
        .emit("config", None, json!({"reason": "env reloaded"}));
    Ok(Json(json!({
        "entries": n, "env_file": folio_core::keys::env_path(),
        "env_file_exists": folio_core::keys::env_path().exists(),
        "keys": status::keys(&cfg), "models": status::models(&cfg),
        "note": "LangSmith tracing starts with the server: a newly added LANGSMITH_API_KEY needs a restart.",
    })))
}

async fn config_get(State(s): State<AppState>) -> ApiResult {
    Ok(Json(settings::view(
        &s.config_path,
        &s.memory.cfg(),
        &s.restart_list(),
    )))
}

async fn config_put(State(s): State<AppState>, Json(body): Json<Val>) -> ApiResult {
    let body = body.get("config").cloned().unwrap_or(body);
    let current = s.memory.cfg();
    let effective = settings::save(&s.config_path, &body).map_err(bad)?;
    let effective = s.apply_overrides(effective);
    let restart = settings::restart_sections(&current, &effective);
    // Storage/embedding changes wait for a restart: keep the running values for them.
    let mut live = effective.clone();
    live.storage = current.storage.clone();
    live.embeddings = current.embeddings.clone();
    live.obs = current.obs.clone();
    live.http = current.http.clone();
    s.memory.set_config(live).map_err(|e| bad(e.to_string()))?;
    if let Ok(mut g) = s.restart.lock() {
        for r in restart {
            if !g.contains(&r) {
                g.push(r);
            }
        }
    }
    s.memory
        .emit("config", None, json!({"reason": "settings saved"}));
    Ok(Json(settings::view(
        &s.config_path,
        &s.memory.cfg(),
        &s.restart_list(),
    )))
}

async fn models(Path(provider): Path<String>) -> ApiResult {
    let list = folio_llm::list_models(&provider)
        .await
        .map_err(|e| bad(e.to_string()))?;
    Ok(Json(json!({"provider": provider, "models": list})))
}

// ----- read-only Cypher -----------------------------------------------------------------------

#[derive(Deserialize)]
struct CypherBody {
    cypher: String,
    #[serde(default)]
    params: Option<Val>,
    #[serde(default)]
    limit: Option<usize>,
}

const MAX_ROWS: usize = 500;

async fn cypher(State(s): State<AppState>, Json(b): Json<CypherBody>) -> ApiResult {
    if b.cypher.trim().is_empty() {
        return Err(bad("write a Cypher query"));
    }
    let g = s.memory.graph.clone();
    let q = b.cypher.clone();
    let kind = blocking(move || g.query_type(&q).map_err(|e| e.to_string()))
        .await
        .map_err(|e| bad(e.1))?;
    if kind != "r" {
        return Err(bad(format!(
            "this box is read-only: the query would {} (Relate classifies it as '{kind}')",
            if kind == "s" {
                "change the schema"
            } else {
                "write to the graph"
            }
        )));
    }
    let limit = b.limit.unwrap_or(MAX_ROWS).clamp(1, MAX_ROWS);
    let g = s.memory.graph.clone();
    let params = b.params.unwrap_or_else(|| json!({}));
    let started = std::time::Instant::now();
    let rows = blocking(move || g.query_sync(&b.cypher, params).map_err(|e| e.to_string()))
        .await
        .map_err(|e| bad(e.1))?;
    let total = rows.len();
    let rows: Vec<Val> = rows.into_iter().take(limit).map(Val::Object).collect();
    let columns: Vec<String> = rows
        .first()
        .and_then(|r| r.as_object())
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default();
    Ok(Json(json!({
        "columns": columns, "rows": rows, "total": total, "truncated": total > limit,
        "limit": limit, "ms": started.elapsed().as_millis() as u64,
    })))
}

// ----- live events ----------------------------------------------------------------------------

fn sse_from(
    rx: tokio::sync::broadcast::Receiver<Val>,
    session: Option<String>,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let st = BroadcastStream::new(rx).filter_map(move |m| {
        let v = m.ok()?;
        if let Some(sid) = &session
            && v["session"].as_str() != Some(sid.as_str())
        {
            return None;
        }
        let kind = v["kind"].as_str().unwrap_or("message").to_string();
        Some(Ok(SseEvent::default().event(kind).data(v.to_string())))
    });
    Sse::new(st).keep_alive(KeepAlive::default())
}

async fn stream_all(
    State(s): State<AppState>,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    sse_from(s.memory.bus.subscribe(), None)
}

async fn stream_session(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    sse_from(s.memory.bus.subscribe(), Some(id))
}

// ----- jobs -----------------------------------------------------------------------------------

async fn jobs_list(State(s): State<AppState>) -> ApiResult {
    Ok(Json(json!(s.jobs.list())))
}

async fn job_get(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    s.jobs
        .get(&id)
        .map(|j| Json(json!(j)))
        .ok_or_else(|| not_found("no such job"))
}

async fn job_cancel(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let j = s.jobs.cancel(&id).ok_or_else(|| not_found("no such job"))?;
    if j.kind == "agent"
        && let Some(sid) = &j.session
    {
        mark_stopped(&s, sid).await;
    }
    Ok(Json(json!(j)))
}

async fn mark_stopped(s: &AppState, session: &str) {
    let _ = s
        .memory
        .graph
        .query(
            "MATCH (x:Session {id: $s}) WHERE x.status = 'running' SET x.status = 'stopped'",
            json!({"s": session}),
        )
        .await;
    s.memory
        .emit("stopped", Some(session), json!({"session": session}));
}

// ----- strategies, bench, traces --------------------------------------------------------------

async fn strategies(State(s): State<AppState>) -> ApiResult {
    let g = s.memory.graph.clone();
    let model = s
        .memory
        .llm()
        .role(folio_core::Role::Orchestrator)
        .model_id()
        .to_string();
    let v = blocking(move || {
        let current = folio_agents::strategy::stats(&g, &model).map_err(|e| e.to_string())?;
        let all = folio_agents::strategy::all_stats(&g).map_err(|e| e.to_string())?;
        let decisions = g
            .query_sync(
                "MATCH (d:Decision {kind: 'strategy'}) RETURN d.id AS id, d.session AS session, d.choice AS choice, \
                 d.text AS reason, d.model AS model, d.manual AS manual, d.scores_json AS scores, d.created_at AS at \
                 ORDER BY at DESC LIMIT 30",
                json!({}),
            )
            .map_err(|e| e.to_string())?;
        Ok(json!({"model": model, "current": current, "all": all, "decisions": decisions}))
    })
    .await?;
    Ok(Json(v))
}

async fn bench(State(s): State<AppState>) -> ApiResult {
    let dir = s.bench_dir.clone();
    let summary: Option<Val> = std::fs::read_to_string(dir.join("summary.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .map(|it| {
            it.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.ends_with(".json") || n.ends_with(".csv") || n.ends_with(".toml"))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    let criterion: Option<Val> = std::fs::read_to_string(dir.join("criterion.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    Ok(Json(
        json!({"summary": summary, "criterion": criterion, "files": files, "dir": dir}),
    ))
}

#[derive(Deserialize)]
struct TracesQuery {
    #[serde(default)]
    limit: Option<usize>,
}

/// The tail of the local JSONL trace file.
async fn traces(
    State(s): State<AppState>,
    Query(q): Query<TracesQuery>,
) -> Result<String, ApiError> {
    let path = s.memory.cfg().obs.trace_file.clone();
    let text = tokio::fs::read_to_string(&path).await.unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    let n = q.limit.unwrap_or(5000).min(50_000);
    Ok(lines[lines.len().saturating_sub(n)..].join("\n"))
}

// ----- demo -----------------------------------------------------------------------------------

async fn demo_get(State(s): State<AppState>) -> ApiResult {
    let dir = s.demo_dir.clone();
    let tasks = folio_agents::demo::load_tasks(&dir).ok();
    let entries = status::count_json(&dir.join("replay"));
    let session = tasks.as_ref().map(|t| t.session.clone());
    let last = match &session {
        Some(sid) => s
            .memory
            .graph
            .query(
                "MATCH (r:Run {session: $s, kind: 'demo'}) RETURN r.metrics_json AS m, r.ended_at AS at \
                 ORDER BY at DESC LIMIT 1",
                json!({"s": sid}),
            )
            .await?
            .first()
            .and_then(|r| r["m"].as_str().and_then(|m| serde_json::from_str::<Val>(m).ok())),
        None => None,
    };
    let running = session
        .as_deref()
        .and_then(|sid| s.jobs.running("demo", sid));
    Ok(Json(json!({
        "dir": dir, "recorded": entries > 0, "replay_entries": entries,
        "session": session,
        "questions": tasks.as_ref().map(|t| t.memory_questions.len()),
        "task": tasks.as_ref().map(|t| t.long_task.task.clone()),
        "agent_turns": tasks.as_ref().and_then(|t| t.long_task.max_turns),
        "events": std::fs::read_to_string(dir.join("scenario").join("events.jsonl"))
            .map(|t| t.lines().filter(|l| !l.trim().is_empty()).count()).unwrap_or(0),
        "docs": std::fs::read_dir(dir.join("corpus")).map(|it| it.count()).unwrap_or(0),
        "last_report": last,
        "running_job": running,
    })))
}

#[derive(Deserialize, Default)]
struct DemoBody {
    #[serde(default)]
    skip_agent: bool,
}

async fn demo_run(State(s): State<AppState>, body: Option<Json<DemoBody>>) -> ApiResult {
    let b = body.map(|Json(b)| b).unwrap_or_default();
    let dir = s.demo_dir.clone();
    let tasks = folio_agents::demo::load_tasks(&dir).map_err(|e| bad(e.to_string()))?;
    if status::count_json(&dir.join("replay")) == 0 {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "the demo has not been recorded yet: demo/replay/ is empty (the maintainer records it once with \
             `folio demo --record`)"
                .into(),
        ));
    }
    let mem = s.memory.clone();
    let out_dir = s.sessions_dir.clone();
    let session = tasks.session.clone();
    let session_id = session.clone();
    let job = s
        .jobs
        .spawn(
            "demo",
            Some(&session),
            "Run demo (replay, no key needed)",
            true,
            true,
            move |ctx: JobCtx| async move {
                let c2 = ctx.clone();
                let progress = move |stage: &str, data: Val| {
                    if let Some(m) = data["message"].as_str() {
                        c2.log(m.to_string());
                    } else if stage == "answer" {
                        c2.log(format!(
                            "{} {} -> {}",
                            if data["correct"].as_bool() == Some(true) {
                                "✓"
                            } else {
                                "✗"
                            },
                            data["question"].as_str().unwrap_or(""),
                            data["answer"].as_str().unwrap_or("")
                        ));
                    }
                    c2.progress(json!({"stage": stage, "data": data}));
                };
                let opts = folio_agents::demo::DemoOpts {
                    dir,
                    record: false,
                    skip_agent: b.skip_agent,
                };
                // Replay in a private copy of the committed store, then copy the session into the working
                // store. Recorded prompts only match when the full-text index holds what it held at recording
                // time: its BM25 statistics span every session, so other sessions' documents change rankings.
                let cfg = mem.cfg();
                let private = cfg.storage.state_dir.join("demo-run.rl");
                let _ = std::fs::remove_file(&private);
                if cfg.storage.seed.exists() {
                    std::fs::copy(&cfg.storage.seed, &private).map_err(|e| format!("copy the demo store: {e}"))?;
                }
                let pg = folio_graph::Graph::open(&private, cfg.embeddings.dims).map_err(|e| e.to_string())?;
                let pmem = Memory::new(cfg.clone(), pg.clone(), mem.embedder.clone(), mem.llm())
                    .with_bus(mem.bus.clone());
                let fwd = forward_progress(&mem, &ctx, &session_id);
                let rep = folio_agents::demo::run_demo(&pmem, &opts, &progress).await;
                fwd.abort();
                let rep = rep.map_err(|e| e.to_string())?;
                ctx.log("copying the demo session into the working store".to_string());
                mem.reset(&rep.session).await.map_err(|e| e.to_string())?;
                let (src, dst, sid) = (pg.clone(), mem.graph.clone(), rep.session.clone());
                tokio::task::spawn_blocking(move || export::copy_session(&src, &dst, &sid))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
                drop(pmem);
                drop(pg);
                let _ = std::fs::remove_file(&private);
                // Pages showing the session reload from the working store now.
                mem.emit("ingested", Some(&rep.session), json!({}));
                ctx.log(format!(
                    "{}/{} memory answers correct; replay hits {} misses {}",
                    rep.correct,
                    rep.questions.len(),
                    rep.replay_hits,
                    rep.replay_misses
                ));
                let (g, d, sid) = (mem.graph.clone(), mem.derive.clone(), rep.session.clone());
                let doc = tokio::task::spawn_blocking(move || export::export_session(&g, &d, &sid))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
                let _ = std::fs::create_dir_all(&out_dir);
                let _ = std::fs::write(
                    out_dir.join(format!("{}.json", rep.session)),
                    serde_json::to_string(&doc).unwrap_or_default(),
                );
                Ok(json!(rep))
            },
        )
        .map_err(busy)?;
    Ok(Json(json!({"job": job})))
}

// ----- sessions -------------------------------------------------------------------------------

#[derive(Deserialize, Default)]
struct CreateSession {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

fn clean_id(s: &str) -> String {
    s.trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

async fn create_session(State(s): State<AppState>, body: Option<Json<CreateSession>>) -> ApiResult {
    let b = body.map(|Json(b)| b).unwrap_or_default();
    let id =
        b.id.as_deref()
            .map(clean_id)
            .filter(|x| !x.is_empty())
            .unwrap_or_else(|| folio_core::new_id("ses"));
    let title = b.title.unwrap_or_else(|| id.clone());
    s.memory
        .graph
        .query(
            "MERGE (x:Session {id: $id}) ON CREATE SET x.session = $id, x.created_at = $t, x.status = 'new' \
             SET x.title = $title",
            json!({"id": id, "title": title, "t": folio_core::now_rfc3339()}),
        )
        .await?;
    s.memory
        .emit("session", Some(&id), json!({"action": "created", "id": id}));
    Ok(Json(json!({"id": id, "title": title})))
}

async fn list_sessions(State(s): State<AppState>) -> ApiResult {
    let rows = s
        .memory
        .graph
        .query(
            "MATCH (x:Session) RETURN x.id AS id, x.title AS title, x.status AS status, x.mode AS mode, \
             x.created_at AS created_at, COUNT { MATCH (n {session: x.id}) } AS nodes, \
             COUNT { MATCH (d:Derived {session: x.id}) } AS derived, \
             COUNT { MATCH (t:Turn {session: x.id}) } AS turns, \
             COUNT { MATCH (e:Event {session: x.id}) } AS events \
             ORDER BY created_at DESC",
            json!({}),
        )
        .await?;
    Ok(Json(json!(rows)))
}

async fn get_session(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let g = s.memory.graph.clone();
    let v = blocking(move || {
        let e = |x: folio_graph::GraphError| x.to_string();
        let ses = g
            .query_sync("MATCH (x:Session {id: $s}) RETURN x AS session", json!({"s": id}))
            .map_err(e)?;
        let Some(session) = ses.first().map(|r| r["session"].clone()) else {
            return Ok(Val::Null);
        };
        let plan = g
            .query_sync(
                "MATCH (x:Session {id: $s})-[:HAS_GOAL]->(goal:Goal) OPTIONAL MATCH (goal)-[:DECOMPOSES]->(sg:Subgoal) \
                 OPTIONAL MATCH (a:Artifact)-[:RESULT_OF]->(sg) \
                 WITH goal, sg, collect(a.id)[0] AS art ORDER BY sg.order \
                 RETURN goal.id AS goal_id, goal.text AS goal, collect({id: sg.id, text: sg.text, status: sg.status, \
                 order: sg.order, result: sg.result_summary, agent: sg.agent, artifact: art}) AS subgoals",
                json!({"s": id}),
            )
            .map_err(e)?;
        let counts = g
            .query_sync(
                "MATCH (n {session: $s}) RETURN labels(n)[0] AS label, count(*) AS n ORDER BY n DESC",
                json!({"s": id}),
            )
            .map_err(e)?;
        let runs = g
            .query_sync(
                "MATCH (r:Run {session: $s}) RETURN r.id AS id, r.kind AS kind, r.started_at AS started_at, \
                 r.ended_at AS ended_at, r.metrics_json AS metrics ORDER BY started_at DESC",
                json!({"s": id}),
            )
            .map_err(e)?;
        let runs: Vec<Val> = runs
            .into_iter()
            .map(|mut r| {
                let m = r
                    .remove("metrics")
                    .and_then(|m| m.as_str().and_then(|x| serde_json::from_str::<Val>(x).ok()));
                r.insert("metrics".into(), m.unwrap_or(Val::Null));
                Val::Object(r)
            })
            .collect();
        let decision = g
            .query_sync(
                "MATCH (d:Decision {session: $s, kind: 'strategy'}) RETURN d.choice AS choice, d.text AS reason, \
                 d.model AS model, d.manual AS manual, d.scores_json AS scores, d.created_at AS at \
                 ORDER BY at DESC LIMIT 1",
                json!({"s": id}),
            )
            .map_err(e)?;
        let tokens = g
            .query_sync(
                "MATCH (t:Turn {session: $s}) RETURN t.index AS index, t.agent AS agent, \
                 t.context_tokens AS context_tokens, t.tokens_in AS tokens_in, t.tokens_out AS tokens_out \
                 ORDER BY index",
                json!({"s": id}),
            )
            .map_err(e)?;
        Ok(json!({"session": session, "plan": plan.first(), "counts": counts, "runs": runs,
                  "strategy": decision.first(), "turn_tokens": tokens,
                  "budget": null}))
    })
    .await?;
    if v.is_null() {
        return Err(not_found("no such session"));
    }
    let mut v = v;
    v["budget"] = json!(s.memory.cfg().context.budget_tokens);
    Ok(Json(v))
}

async fn delete_session(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    if let Some(j) = s
        .jobs
        .list()
        .iter()
        .find(|j| j.status == "running" && j.session.as_deref() == Some(&id))
    {
        return Err(ApiError(
            StatusCode::CONFLICT,
            format!("'{}' is running on this session; cancel it first", j.title),
        ));
    }
    s.memory.reset(&id).await?;
    s.memory
        .emit("session", Some(&id), json!({"action": "deleted", "id": id}));
    Ok(Json(json!({"ok": true})))
}

async fn turns(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let rows = s
        .memory
        .graph
        .query(
            "MATCH (t:Turn {session: $s}) OPTIONAL MATCH (c:ContextSnapshot)-[:SNAPSHOT_OF]->(t) \
             RETURN t.id AS id, t.index AS index, coalesce(t.agent, 'orchestrator') AS agent, t.role AS role, \
             t.subgoal AS subgoal, t.model AS model, t.tokens_in AS tokens_in, t.tokens_out AS tokens_out, \
             t.context_tokens AS context_tokens, t.text AS text, t.started_at AS started_at, \
             t.messages_json AS messages, c.id AS snapshot ORDER BY index",
            json!({"s": id}),
        )
        .await?;
    let rows: Vec<Val> = rows
        .into_iter()
        .map(|mut r| {
            let m = r
                .remove("messages")
                .and_then(|m| m.as_str().and_then(|x| serde_json::from_str::<Val>(x).ok()));
            r.insert("messages".into(), m.unwrap_or(Val::Null));
            Val::Object(r)
        })
        .collect();
    Ok(Json(json!(rows)))
}

/// Which agent (orchestrator or sub-agent per subgoal) produced which nodes.
async fn agents(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let rows = s
        .memory
        .graph
        .query(
            "MATCH (t:Turn {session: $s}) OPTIONAL MATCH (t)-[r:PRODUCED|READ]->(n) \
             WITH coalesce(t.agent, 'orchestrator') AS agent, t, collect({id: n.id, label: labels(n)[0], rel: type(r)}) AS ns \
             RETURN agent, count(DISTINCT t) AS turns, sum(coalesce(t.tokens_in, 0) + coalesce(t.tokens_out, 0)) AS tokens, \
             collect(ns) AS nodes ORDER BY agent",
            json!({"s": id}),
        )
        .await?;
    let out: Vec<Val> = rows
        .into_iter()
        .map(|r| {
            let mut nodes: Vec<Val> = r["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|x| x.as_array().cloned().unwrap_or_default())
                .filter(|n| !n["id"].is_null())
                .collect();
            nodes.dedup_by(|a, b| a["id"] == b["id"]);
            json!({"agent": r["agent"], "turns": r["turns"], "tokens": r["tokens"], "nodes": nodes})
        })
        .collect();
    Ok(Json(json!(out)))
}

#[derive(Deserialize)]
struct GraphQuery {
    #[serde(default)]
    labels: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

async fn session_graph(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<GraphQuery>,
) -> ApiResult {
    let labels: Option<Vec<String>> = q
        .labels
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.split(',').map(|x| x.trim().to_string()).collect());
    let limit = q.limit.unwrap_or(2000).min(10_000);
    let g = s.memory.graph.clone();
    let v = blocking(move || {
        export::graph_json(&g, &id, labels.as_deref(), limit).map_err(|e| e.to_string())
    })
    .await?;
    Ok(Json(v))
}

/// The working set compiled for one turn ("in the prompt", with reasons) and what that turn
/// filed in the graph.
async fn context(State(s): State<AppState>, Path((id, turn)): Path<(String, i64)>) -> ApiResult {
    let g = s.memory.graph.clone();
    let v = blocking(move || {
        let e = |x: folio_graph::GraphError| x.to_string();
        let snap = g
            .query_sync(
                "MATCH (c:ContextSnapshot {session: $s, turn_index: $t}) OPTIONAL MATCH (c)-[i:INCLUDED]->(n) \
                 WITH c, collect({id: n.id, label: labels(n)[0], text: coalesce(n.text, n.name, n.key), section: i.section, \
                 rank: i.rank, tokens: i.tokens, reason: i.reason, score: i.score}) AS included \
                 RETURN c.id AS id, c.budget AS budget, c.tokens_used AS tokens_used, c.sections_json AS sections, \
                 included, c.created_at AS at ORDER BY at DESC LIMIT 1",
                json!({"s": id, "t": turn}),
            )
            .map_err(e)?;
        let filed = g
            .query_sync(
                "MATCH (t:Turn {session: $s, index: $t}) \
                 OPTIONAL MATCH (t)-[r:PRODUCED|READ]->(n) \
                 WITH t, collect({id: n.id, label: labels(n)[0], text: coalesce(n.text, n.title, n.name), how: type(r)}) AS a \
                 OPTIONAL MATCH (art:Artifact)-[:FILED_FROM]->(t) \
                 RETURN t.agent AS agent, t.text AS text, t.model AS model, a, \
                 collect({id: art.id, label: 'Artifact', text: coalesce(art.summary, art.title), how: 'FILED_FROM', \
                 tokens: art.tokens}) AS arts",
                json!({"s": id, "t": turn}),
            )
            .map_err(e)?;
        Ok((snap, filed))
    })
    .await?;
    let (snap, filed) = v;
    let Some(mut r) = snap.into_iter().next() else {
        return Err(not_found("no context snapshot for that turn"));
    };
    if let Some(sec) = r
        .remove("sections")
        .and_then(|m| m.as_str().and_then(|x| serde_json::from_str::<Val>(x).ok()))
    {
        r.insert("sections".into(), sec);
    }
    let mut f: Vec<Val> = Vec::new();
    let mut turn_info = Val::Null;
    if let Some(row) = filed.first() {
        for col in ["a", "arts"] {
            for n in row[col].as_array().into_iter().flatten() {
                if !n["id"].is_null() {
                    f.push(n.clone());
                }
            }
        }
        turn_info = json!({"agent": row["agent"], "text": row["text"], "model": row["model"]});
    }
    r.insert("filed".into(), json!(f));
    r.insert("turn".into(), turn_info);
    Ok(Json(Val::Object(r)))
}

#[derive(Deserialize)]
struct CompileBody {
    focus: String,
    #[serde(default)]
    goal: Option<String>,
    #[serde(default)]
    subgoal: Option<String>,
}

/// Compile a working set for a focus text now (writes a ContextSnapshot with turn index -1).
async fn compile_context(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<CompileBody>,
) -> ApiResult {
    let (g, e, cfg) = (
        s.memory.graph.clone(),
        s.memory.embedder.clone(),
        s.memory.cfg(),
    );
    let v = blocking(move || {
        let c = folio_context::Compiler::new(g, e, cfg.context.clone());
        let out = c
            .compile(&folio_context::CompileInput {
                session: id,
                turn_index: -1,
                system: "You are a Folio agent.".into(),
                goal_id: b.goal,
                active_subgoal: b.subgoal,
                focus: b.focus,
                ..Default::default()
            })
            .map_err(|e| e.to_string())?;
        let system = out
            .messages
            .first()
            .map(|m| m.content.clone())
            .unwrap_or_default();
        let mut v = serde_json::to_value(&out).map_err(|e| e.to_string())?;
        v["system"] = json!(system);
        Ok(v)
    })
    .await?;
    Ok(Json(v))
}

#[derive(Deserialize)]
struct RecallBody {
    query: String,
    #[serde(default)]
    k: Option<usize>,
}

async fn recall(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<RecallBody>,
) -> ApiResult {
    let (g, e, cfg) = (
        s.memory.graph.clone(),
        s.memory.embedder.clone(),
        s.memory.cfg(),
    );
    let v = blocking(move || {
        let r = folio_context::Recall::new(g, e, cfg.recall.rrf_k);
        let items = r
            .recall(
                &id,
                &b.query,
                b.k.unwrap_or(cfg.recall.k).clamp(1, 30),
                None,
            )
            .map_err(|e| e.to_string())?;
        Ok(json!(items))
    })
    .await?;
    Ok(Json(v))
}

/// Folders on the server that hold a document corpus.
async fn corpora(State(s): State<AppState>) -> ApiResult {
    let mut out = Vec::new();
    let mut add = |p: PathBuf| {
        let n = std::fs::read_dir(&p)
            .map(|it| {
                it.filter_map(|e| e.ok())
                    .filter(|e| {
                        e.path()
                            .extension()
                            .is_some_and(|x| x == "md" || x == "txt")
                    })
                    .count()
            })
            .unwrap_or(0);
        if n > 0 {
            out.push(json!({"path": p, "docs": n}));
        }
    };
    add(s.demo_dir.join("corpus"));
    let up = s.memory.cfg().storage.state_dir.join("uploads");
    if let Ok(it) = std::fs::read_dir(&up) {
        for e in it.flatten() {
            add(e.path());
        }
    }
    Ok(Json(json!(out)))
}

#[derive(Deserialize)]
struct UploadFile {
    name: String,
    text: String,
}

#[derive(Deserialize)]
struct CorpusBody {
    #[serde(default)]
    dir: Option<String>,
    #[serde(default)]
    files: Vec<UploadFile>,
}

async fn corpus_load(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<CorpusBody>,
) -> ApiResult {
    let dir = if !b.files.is_empty() {
        let d = s
            .memory
            .cfg()
            .storage
            .state_dir
            .join("uploads")
            .join(clean_id(&id));
        std::fs::create_dir_all(&d)?;
        for f in &b.files {
            let name = FsPath::new(&f.name)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "doc.md".into());
            let name = if name.ends_with(".md") || name.ends_with(".txt") {
                name
            } else {
                format!("{name}.md")
            };
            std::fs::write(d.join(name), &f.text)?;
        }
        d
    } else {
        PathBuf::from(b.dir.ok_or_else(|| bad("give dir or files"))?)
    };
    if !dir.is_dir() {
        return Err(bad(format!(
            "{} is not a folder on the server",
            dir.display()
        )));
    }
    let mem = s.memory.clone();
    let sid = id.clone();
    let job = s
        .jobs
        .spawn(
            "corpus",
            Some(&id),
            format!("Load documents from {}", dir.display()),
            false,
            true,
            move |ctx: JobCtx| async move {
                mem.ensure_session(&sid).await.map_err(|e| e.to_string())?;
                ctx.log(format!(
                    "embedding and loading documents from {}",
                    dir.display()
                ));
                let (g, e, s2) = (mem.graph.clone(), mem.embedder.clone(), sid.clone());
                let n = tokio::task::spawn_blocking(move || {
                    folio_agents::corpus::load(&g, &e, &s2, &dir)
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
                ctx.log(format!("{n} documents loaded"));
                mem.emit("corpus", Some(&sid), json!({"docs": n}));
                Ok(json!({"docs": n}))
            },
        )
        .map_err(busy)?;
    Ok(Json(json!({"job": job})))
}

// ----- agent runs -----------------------------------------------------------------------------

#[derive(Deserialize)]
struct RunBody {
    task: String,
    #[serde(default)]
    max_turns: Option<usize>,
    /// Server-side directory of documents to load first.
    #[serde(default)]
    corpus: Option<String>,
    /// `auto` | `isolate` | `compile` | `compile_summary`
    #[serde(default)]
    strategy: Option<String>,
}

fn job_sink(ctx: &JobCtx) -> folio_agents::EventSink {
    let c = ctx.clone();
    Arc::new(move |kind: &str, payload: Val| {
        if let Some(line) = describe_event(kind, &payload) {
            c.log(line);
        }
        if kind == "turn" {
            c.progress(
                json!({"stage": "turn", "turn": payload["index"], "agent": payload["agent"]}),
            );
        }
    })
}

async fn run_session(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<RunBody>,
) -> ApiResult {
    if b.task.trim().is_empty() {
        return Err(bad("describe the task"));
    }
    let cfg = s.memory.cfg();
    let choice = StrategyChoice::parse(b.strategy.as_deref().unwrap_or(&cfg.agents.strategy))
        .ok_or_else(|| bad("strategy must be auto, isolate, compile or compile_summary"))?;
    let opts = RunOpts {
        max_turns: b.max_turns.unwrap_or(cfg.agents.max_turns).clamp(1, 200),
        strategy: choice,
    };
    let mem = s.memory.clone();
    let sid = id.clone();
    let task = b.task.clone();
    let corpus = b.corpus.clone();
    let job = s
        .jobs
        .spawn(
            "agent",
            Some(&id),
            format!("Agent: {}", trunc(&b.task, 60)),
            false,
            true,
            move |ctx: JobCtx| async move {
                mem.ensure_session(&sid).await.map_err(|e| e.to_string())?;
                if let Some(dir) = corpus.filter(|d| !d.trim().is_empty()) {
                    ctx.log(format!("loading corpus {dir}"));
                    let (g, e, s2) = (mem.graph.clone(), mem.embedder.clone(), sid.clone());
                    let n = tokio::task::spawn_blocking(move || {
                        folio_agents::corpus::load(&g, &e, &s2, FsPath::new(&dir))
                    })
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
                    ctx.log(format!("{n} documents in the corpus"));
                }
                let agent = Agent::new(&mem).with_sink(job_sink(&ctx));
                let res = agent
                    .run(&sid, &task, &opts)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(json!(res))
            },
        )
        .map_err(busy)?;
    Ok(Json(json!({"job": job, "session": id})))
}

#[derive(Deserialize, Default)]
struct ResumeBody {
    #[serde(default)]
    max_turns: Option<usize>,
    #[serde(default)]
    strategy: Option<String>,
}

async fn resume_session(
    State(s): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<ResumeBody>>,
) -> ApiResult {
    let b = body.map(|Json(b)| b).unwrap_or_default();
    let cfg = s.memory.cfg();
    let choice = StrategyChoice::parse(b.strategy.as_deref().unwrap_or("auto"))
        .ok_or_else(|| bad("strategy must be auto, isolate, compile or compile_summary"))?;
    let opts = RunOpts {
        max_turns: b.max_turns.unwrap_or(cfg.agents.max_turns).clamp(1, 200),
        strategy: choice,
    };
    let mem = s.memory.clone();
    let sid = id.clone();
    let job = s
        .jobs
        .spawn(
            "agent",
            Some(&id),
            "Agent: resume",
            false,
            true,
            move |ctx: JobCtx| async move {
                let agent = Agent::new(&mem).with_sink(job_sink(&ctx));
                let res = agent.resume(&sid, &opts).await.map_err(|e| e.to_string())?;
                Ok(json!(res))
            },
        )
        .map_err(busy)?;
    Ok(Json(json!({"job": job, "session": id})))
}

async fn stop_session(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let Some(job) = s.jobs.running("agent", &id) else {
        return Err(not_found("no agent is running on this session"));
    };
    let j = s.jobs.cancel(&job);
    mark_stopped(&s, &id).await;
    Ok(Json(json!({"job": j})))
}

// ----- memory (website jobs) ------------------------------------------------------------------

/// Copy the memory's `progress` events for `session` into the job (log line + progress) until aborted.
fn forward_progress(mem: &Arc<Memory>, ctx: &JobCtx, session: &str) -> tokio::task::JoinHandle<()> {
    let mut rx = mem.bus.subscribe();
    let (ctx, session) = (ctx.clone(), session.to_string());
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(v) => {
                    if v["kind"] == "progress" && v["session"].as_str() == Some(session.as_str()) {
                        if let Some(m) = v["data"]["message"].as_str() {
                            ctx.log(m.to_string());
                        }
                        ctx.progress(v["data"].clone());
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    })
}

#[derive(Deserialize)]
struct IngestJobBody {
    events: Vec<EventIn>,
    #[serde(default)]
    extract_rules: Option<bool>,
}

async fn ingest_job(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<IngestJobBody>,
) -> ApiResult {
    if b.events.is_empty() {
        return Err(bad("no events to ingest"));
    }
    let n = b.events.len();
    let mem = s.memory.clone();
    let sid = id.clone();
    let job = s
        .jobs
        .spawn(
            "ingest",
            Some(&id),
            format!("Ingest {n} events"),
            false,
            true,
            move |ctx: JobCtx| async move {
                ctx.log(format!("storing {n} events, then extracting facts and rules"));
                let fwd = forward_progress(&mem, &ctx, &sid);
                let rep = mem
                    .ingest(
                        &sid,
                        b.events,
                        &IngestOpts {
                            extract_rules: b.extract_rules.unwrap_or(true),
                            defer: false,
                        },
                    )
                    .await;
                fwd.abort();
                let rep = rep.map_err(|e| e.to_string())?;
                ctx.log(format!(
                    "{} facts ({} superseded), {} rules added, {} rejected, {} derived values changed",
                    rep.facts,
                    rep.superseded,
                    rep.rules_added.len(),
                    rep.rules_rejected.len(),
                    rep.derived_changed
                ));
                Ok(json!(rep))
            },
        )
        .map_err(busy)?;
    Ok(Json(json!({"job": job})))
}

#[derive(Deserialize)]
struct AskJobBody {
    question: String,
    #[serde(default)]
    use_derived: Option<bool>,
    #[serde(default)]
    as_of: Option<String>,
}

async fn ask_job(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<AskJobBody>,
) -> ApiResult {
    if b.question.trim().is_empty() {
        return Err(bad("ask a question"));
    }
    let mem = s.memory.clone();
    let sid = id.clone();
    let job = s
        .jobs
        .spawn(
            "ask",
            Some(&id),
            format!("Ask: {}", trunc(&b.question, 60)),
            false,
            false,
            move |ctx: JobCtx| async move {
                ctx.log(
                    "extracting any new events, then gathering derived values, facts and events",
                );
                let fwd = forward_progress(&mem, &ctx, &sid);
                let opts = AskOpts {
                    use_derived: b.use_derived.unwrap_or(true),
                    as_of: b.as_of.filter(|x| !x.trim().is_empty()),
                    ..Default::default()
                };
                let ans = mem.ask(&sid, &b.question, &opts).await;
                fwd.abort();
                let ans = ans.map_err(|e| e.to_string())?;
                ctx.log(format!("answer: {}", trunc(&ans.answer, 200)));
                Ok(json!({"question": b.question, "answer": ans}))
            },
        )
        .map_err(busy)?;
    Ok(Json(json!({"job": job})))
}

// ----- derive ---------------------------------------------------------------------------------

async fn rules_list(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let rows = s
        .memory
        .graph
        .query(
            "MATCH (r:Rule {session: $s}) OPTIONAL MATCH (r)-[:EXTRACTED_FROM]->(e:Event) \
             RETURN r.id AS id, r.name AS name, r.kind AS kind, r.spec_json AS spec, r.description AS description, \
             r.source_text AS source_text, r.created_at AS created_at, e.ext_id AS source_event, \
             COUNT { MATCH (d:Derived {session: $s, rule: r.name}) } AS values ORDER BY name",
            json!({"s": id}),
        )
        .await?;
    let rows: Vec<Val> = rows
        .into_iter()
        .map(|mut r| {
            let spec = r
                .remove("spec")
                .and_then(|m| m.as_str().and_then(|x| serde_json::from_str::<Val>(x).ok()));
            r.insert("spec".into(), spec.unwrap_or(Val::Null));
            Val::Object(r)
        })
        .collect();
    Ok(Json(json!(rows)))
}

#[derive(Deserialize)]
struct RuleBody {
    spec: Val,
    #[serde(default)]
    source_text: Option<String>,
}

async fn rule_put(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<RuleBody>,
) -> ApiResult {
    let spec = folio_derive::RuleSpec::from_json(&b.spec)
        .map_err(|e| bad(format!("rule rejected: {e}")))?;
    let name = spec.name.clone();
    s.memory.ensure_session(&id).await?;
    let (d, sid, src) = (s.memory.derive.clone(), id.clone(), b.source_text.clone());
    let rep = tokio::task::spawn_blocking(move || d.add_rule(&sid, spec, src.as_deref(), None))
        .await?
        .map_err(|e| bad(format!("rule rejected: {e}")))?;
    s.memory.emit(
        "rule",
        Some(&id),
        json!({"added": [name], "changed": rep.changed}),
    );
    if !rep.changed.is_empty() {
        s.memory
            .emit("derived", Some(&id), json!({"changed": rep.changed}));
    }
    Ok(Json(json!({"rule": name, "report": rep})))
}

async fn rule_delete(
    State(s): State<AppState>,
    Path((id, name)): Path<(String, String)>,
) -> ApiResult {
    let (d, sid, n) = (s.memory.derive.clone(), id.clone(), name.clone());
    let rep = tokio::task::spawn_blocking(move || d.remove_rule(&sid, &n))
        .await?
        .map_err(|e| bad(e.to_string()))?;
    s.memory.emit(
        "rule",
        Some(&id),
        json!({"removed": [name], "changed": rep.changed}),
    );
    s.memory
        .emit("derived", Some(&id), json!({"changed": rep.changed}));
    Ok(Json(json!({"report": rep})))
}

async fn facts_list(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let rows = s
        .memory
        .graph
        .query(
            "MATCH (f:Fact {session: $s}) OPTIONAL MATCH (f)-[:EXTRACTED_FROM]->(e:Event) \
             RETURN f.id AS id, f.subject AS subject, f.predicate AS predicate, f.object AS object, \
             f.value_num AS value_num, f.entity_type AS entity_type, f.active AS active, f.negated AS negated, \
             f.valid_from AS valid_from, f.valid_to AS valid_to, e.ext_id AS event, e.text AS event_text \
             ORDER BY valid_from DESC, id LIMIT 1000",
            json!({"s": id}),
        )
        .await?;
    Ok(Json(json!(rows)))
}

#[derive(Deserialize)]
struct FactsBody {
    ops: Vec<folio_derive::FactOp>,
}

async fn facts_apply(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<FactsBody>,
) -> ApiResult {
    if b.ops.is_empty() {
        return Err(bad("no fact operations"));
    }
    s.memory.ensure_session(&id).await?;
    let (d, sid) = (s.memory.derive.clone(), id.clone());
    let rep = tokio::task::spawn_blocking(move || d.apply(&sid, &b.ops))
        .await?
        .map_err(|e| bad(e.to_string()))?;
    s.memory.emit(
        "facts",
        Some(&id),
        json!({"facts": rep.facts, "superseded": rep.superseded}),
    );
    if !rep.changed.is_empty() {
        s.memory
            .emit("derived", Some(&id), json!({"changed": rep.changed}));
    }
    Ok(Json(json!({"report": rep})))
}

async fn verify_job(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let mem = s.memory.clone();
    let sid = id.clone();
    let job = s
        .jobs
        .spawn(
            "verify",
            Some(&id),
            "Verify derived values",
            false,
            true,
            move |ctx: JobCtx| async move {
                ctx.log("recomputing every derived value from scratch and comparing");
                let d = mem.derive.clone();
                let s2 = sid.clone();
                let mism = tokio::task::spawn_blocking(move || d.verify(&s2))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
                let n = mem.derive.list(&sid).map(|l| l.len()).unwrap_or(0);
                ctx.log(if mism.is_empty() {
                    format!("all {n} stored values match")
                } else {
                    format!("{} of {n} values differ", mism.len())
                });
                Ok(json!({"checked": n, "mismatches": mism}))
            },
        )
        .map_err(busy)?;
    Ok(Json(json!({"job": job})))
}

async fn recompute_job(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let mem = s.memory.clone();
    let sid = id.clone();
    let job = s
        .jobs
        .spawn(
            "recompute",
            Some(&id),
            "Recompute derived values",
            false,
            true,
            move |ctx: JobCtx| async move {
                ctx.log("recomputing every rule group");
                let d = mem.derive.clone();
                let s2 = sid.clone();
                let rep = tokio::task::spawn_blocking(move || d.recompute(&s2, |_| true))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
                ctx.log(format!(
                    "{} rules evaluated, {} groups recomputed, {} values changed",
                    rep.rules_evaluated,
                    rep.recomputed,
                    rep.changed.len()
                ));
                mem.emit("derived", Some(&sid), json!({"changed": rep.changed}));
                Ok(json!(rep))
            },
        )
        .map_err(busy)?;
    Ok(Json(json!({"job": job})))
}

async fn derived_list(State(s): State<AppState>, Path(session): Path<String>) -> ApiResult {
    let d = s.memory.derive.clone();
    let v = tokio::task::spawn_blocking(move || d.list(&session)).await??;
    Ok(Json(json!(v)))
}

async fn explain(
    State(s): State<AppState>,
    Path((session, key)): Path<(String, String)>,
) -> ApiResult {
    let d = s.memory.derive.clone();
    match tokio::task::spawn_blocking(move || d.explain(&session, &key)).await?? {
        Some(t) => Ok(Json(t)),
        None => Err(not_found("no such derived key")),
    }
}

// ----- export ---------------------------------------------------------------------------------

async fn export_handler(State(s): State<AppState>, Path(id): Path<String>) -> Response {
    let (g, d, sid) = (s.memory.graph.clone(), s.memory.derive.clone(), id.clone());
    match tokio::task::spawn_blocking(move || export::export_session(&g, &d, &sid)).await {
        Ok(Ok(doc)) => (
            [
                (header::CONTENT_TYPE, "application/json".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{}.json\"", clean_id(&id)),
                ),
            ],
            doc.to_string(),
        )
            .into_response(),
        Ok(Err(e)) => ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn export_rl(State(s): State<AppState>, Path(id): Path<String>) -> Response {
    let cfg = s.memory.cfg();
    let dir = cfg.storage.state_dir.join("exports");
    let _ = std::fs::create_dir_all(&dir);
    let dest = dir.join(format!("{}.rl", clean_id(&id)));
    let (g, sid, d2, dims) = (
        s.memory.graph.clone(),
        id.clone(),
        dest.clone(),
        cfg.embeddings.dims,
    );
    let res = tokio::task::spawn_blocking(move || export::export_rl(&g, &sid, &d2, dims)).await;
    match res {
        Ok(Ok(_)) => match std::fs::read(&dest) {
            Ok(bytes) => {
                let _ = std::fs::remove_file(&dest);
                (
                    [
                        (header::CONTENT_TYPE, "application/octet-stream".to_string()),
                        (
                            header::CONTENT_DISPOSITION,
                            format!("attachment; filename=\"{}.rl\"", clean_id(&id)),
                        ),
                    ],
                    bytes,
                )
                    .into_response()
            }
            Err(e) => ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        },
        Ok(Err(e)) => ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// Save the session export where the Replay page finds it.
async fn publish_session(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let (g, d, sid) = (s.memory.graph.clone(), s.memory.derive.clone(), id.clone());
    let doc = tokio::task::spawn_blocking(move || export::export_session(&g, &d, &sid)).await??;
    std::fs::create_dir_all(&s.sessions_dir)?;
    let path = s.sessions_dir.join(format!("{}.json", clean_id(&id)));
    std::fs::write(&path, doc.to_string())?;
    Ok(Json(
        json!({"path": path, "replay": format!("/replay/{}", clean_id(&id))}),
    ))
}

async fn run_metrics(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let rows = s
        .memory
        .graph
        .query(
            "MATCH (r:Run) WHERE r.id = $id OR r.session = $id RETURN r.id AS id, r.session AS session, \
             r.metrics_json AS metrics, r.started_at AS started_at, r.ended_at AS ended_at ORDER BY started_at DESC LIMIT 1",
            json!({"id": id}),
        )
        .await?;
    let Some(r) = rows.first() else {
        return Err(not_found("no such run"));
    };
    let metrics: Val = r["metrics"]
        .as_str()
        .and_then(|m| serde_json::from_str(m).ok())
        .unwrap_or(Val::Null);
    Ok(Json(
        json!({"id": r["id"], "session": r["session"], "started_at": r["started_at"], "ended_at": r["ended_at"], "metrics": metrics}),
    ))
}

// ----- memory API (benchmark adapter) ---------------------------------------------------------

#[derive(Deserialize)]
#[serde(untagged)]
enum IngestBody {
    Wrapped {
        events: Vec<EventIn>,
        #[serde(default)]
        extract_rules: Option<bool>,
        #[serde(default)]
        defer: Option<bool>,
    },
    Bare(Vec<EventIn>),
}

async fn ingest(
    State(s): State<AppState>,
    Path(ns): Path<String>,
    Json(body): Json<IngestBody>,
) -> ApiResult {
    let (events, rules, defer) = match body {
        IngestBody::Wrapped {
            events,
            extract_rules,
            defer,
        } => (
            events,
            extract_rules.unwrap_or(true),
            defer.unwrap_or(false),
        ),
        IngestBody::Bare(e) => (e, true, false),
    };
    let rep = s
        .memory
        .ingest(
            &ns,
            events,
            &IngestOpts {
                extract_rules: rules,
                defer,
            },
        )
        .await?;
    Ok(Json(serde_json::to_value(rep)?))
}

#[derive(Deserialize)]
struct QueryBody {
    question: String,
    #[serde(default)]
    use_derived: Option<bool>,
    #[serde(default)]
    as_of: Option<String>,
    #[serde(default)]
    compiler: Option<bool>,
    #[serde(default)]
    proactive: Option<bool>,
}

async fn query(
    State(s): State<AppState>,
    Path(ns): Path<String>,
    Json(b): Json<QueryBody>,
) -> ApiResult {
    let opts = AskOpts {
        use_derived: b.use_derived.unwrap_or(true),
        as_of: b.as_of,
        compiler: b.compiler,
        proactive: b.proactive,
    };
    let ans = s.memory.ask(&ns, &b.question, &opts).await?;
    Ok(Json(serde_json::to_value(ans)?))
}

#[derive(Deserialize, Default)]
struct BuildBody {
    #[serde(default)]
    extract_rules: Option<bool>,
}

async fn build(
    State(s): State<AppState>,
    Path(ns): Path<String>,
    body: Option<Json<BuildBody>>,
) -> ApiResult {
    let b = body.map(|Json(b)| b).unwrap_or_default();
    let opts = IngestOpts {
        extract_rules: b.extract_rules.unwrap_or(true),
        defer: false,
    };
    let rep = s.memory.build(&ns, &opts).await?;
    Ok(Json(serde_json::to_value(rep)?))
}

#[derive(Deserialize)]
struct RetrieveBody {
    question: String,
    #[serde(default)]
    as_of: Option<String>,
    #[serde(default)]
    top_k: Option<usize>,
    #[serde(default)]
    use_derived: Option<bool>,
    #[serde(default)]
    compiler: Option<bool>,
    #[serde(default)]
    proactive: Option<bool>,
}

async fn retrieve(
    State(s): State<AppState>,
    Path(ns): Path<String>,
    Json(b): Json<RetrieveBody>,
) -> ApiResult {
    let opts = AskOpts {
        use_derived: b.use_derived.unwrap_or(true),
        as_of: b.as_of,
        compiler: b.compiler,
        proactive: b.proactive,
    };
    let items = s
        .memory
        .retrieve(&ns, &b.question, &opts, b.top_k.unwrap_or(15))
        .await?;
    Ok(Json(json!({"items": items})))
}

async fn reset(State(s): State<AppState>, Path(ns): Path<String>) -> ApiResult {
    s.memory.reset(&ns).await?;
    Ok(Json(json!({"ok": true})))
}
