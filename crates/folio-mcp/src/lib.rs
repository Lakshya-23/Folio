//! MCP server (rmcp): Folio's memory and Derive engine as tools for any MCP client
//! (e.g. `claude mcp add folio -- folio mcp`). stdio by default; the same server is mounted
//! at `/mcp` (streamable HTTP) by `folio serve`.

use std::sync::Arc;

use folio_agents::{AskOpts, EventIn, IngestOpts, Memory};
use folio_derive::{FactOp, NewFact, Retraction, RuleSpec};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value as Json, json};

#[derive(Clone)]
pub struct FolioMcp {
    memory: Arc<Memory>,
}

fn default_session() -> String {
    "default".into()
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct McpFact {
    /// "assert" (default) or "retract".
    #[serde(default)]
    pub op: Option<String>,
    pub subject: String,
    pub predicate: String,
    #[serde(default)]
    pub object: Option<String>,
    #[serde(default)]
    pub value_num: Option<f64>,
    #[serde(default)]
    pub entity_type: Option<String>,
    /// True when the subject holds one value for this predicate at a time (status, owner, price).
    #[serde(default)]
    pub functional: Option<bool>,
    /// RFC 3339 time the fact became true (default: now).
    #[serde(default)]
    pub valid_from: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddFacts {
    #[serde(default = "default_session")]
    pub session: String,
    pub facts: Vec<McpFact>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddRule {
    #[serde(default = "default_session")]
    pub session: String,
    /// Rule spec (JSON DSL): {name, kind: count|sum|min|max|avg|latest|exists|window|expr, key: "name:{subject}",
    /// match: {predicate, entity_type?, object?}, group_by?: subject|object|none, agg?/days? (window),
    /// inputs?/expr? (expr, e.g. inputs ["rooms_booked:{subject}"], expr "rooms_booked >= 3")}.
    pub spec: Json,
    /// The natural-language policy the rule encodes.
    #[serde(default)]
    pub source_text: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KeyArgs {
    #[serde(default = "default_session")]
    pub session: String,
    /// Derived key, e.g. "free_breakfast:RES-PLAT".
    pub key: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SessionArgs {
    #[serde(default = "default_session")]
    pub session: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct McpEvent {
    pub text: String,
    #[serde(default)]
    pub occurred_at: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct IngestArgs {
    #[serde(default = "default_session")]
    pub session: String,
    pub events: Vec<McpEvent>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AskArgs {
    #[serde(default = "default_session")]
    pub session: String,
    pub question: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecallArgs {
    #[serde(default = "default_session")]
    pub session: String,
    pub query: String,
    #[serde(default)]
    pub k: Option<usize>,
}

fn pretty(v: &impl serde::Serialize) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

impl FolioMcp {
    pub fn new(memory: Arc<Memory>) -> Self {
        Self { memory }
    }

    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(Arc<Memory>) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let m = self.memory.clone();
        tokio::task::spawn_blocking(move || f(m))
            .await
            .map_err(|e| e.to_string())?
    }
}

#[tool_router]
impl FolioMcp {
    #[tool(
        description = "Assert or retract facts (subject, predicate, object/value). Derived values that depend on them are recomputed incrementally; the reply lists what changed."
    )]
    async fn folio_add_facts(&self, Parameters(a): Parameters<AddFacts>) -> Result<String, String> {
        self.blocking(move |m| {
            let ops: Vec<FactOp> = a
                .facts
                .into_iter()
                .map(|f| {
                    if f.op.as_deref() == Some("retract") {
                        FactOp::Retract(Retraction { subject: f.subject, predicate: f.predicate, object: f.object, valid_from: f.valid_from, source: None })
                    } else {
                        FactOp::Assert(NewFact {
                            subject: f.subject,
                            predicate: f.predicate,
                            object: f.object,
                            value_num: f.value_num,
                            entity_type: f.entity_type,
                            valid_from: f.valid_from,
                            functional: f.functional.unwrap_or(false),
                            ..Default::default()
                        })
                    }
                })
                .collect();
            m.graph
                .query_sync(
                    "MERGE (s:Session {id: $id}) ON CREATE SET s.title = $id, s.session = $id, s.created_at = $t",
                    json!({"id": a.session, "t": folio_core::now_rfc3339()}),
                )
                .map_err(|e| e.to_string())?;
            let rep = m.derive.apply(&a.session, &ops).map_err(|e| e.to_string())?;
            let changed: Vec<Json> = rep
                .changed
                .iter()
                .map(|k| json!({"key": k, "value": m.derive.get(&a.session, k).ok().flatten()}))
                .collect();
            Ok(pretty(&json!({"facts": rep.facts, "superseded": rep.superseded, "derived_changed": changed})))
        })
        .await
    }

    #[tool(
        description = "Add or replace a derivation rule (validated JSON DSL, never free-form code). Computes all its values immediately."
    )]
    async fn folio_add_rule(&self, Parameters(a): Parameters<AddRule>) -> Result<String, String> {
        self.blocking(move |m| {
            let spec = RuleSpec::from_json(&a.spec).map_err(|e| format!("rule rejected: {e}"))?;
            let rep = m
                .derive
                .add_rule(&a.session, spec, a.source_text.as_deref(), None)
                .map_err(|e| format!("rule rejected: {e}"))?;
            let changed: Vec<Json> = rep
                .changed
                .iter()
                .map(|k| json!({"key": k, "value": m.derive.get(&a.session, k).ok().flatten()}))
                .collect();
            Ok(pretty(&json!({"computed": changed})))
        })
        .await
    }

    #[tool(description = "Current value of a derived key.")]
    async fn folio_get(&self, Parameters(a): Parameters<KeyArgs>) -> Result<String, String> {
        self.blocking(move |m| {
            match m
                .derive
                .get(&a.session, &a.key)
                .map_err(|e| e.to_string())?
            {
                Some(v) => Ok(pretty(&json!({"key": a.key, "value": v}))),
                None => Err(format!("no derived key '{}'", a.key)),
            }
        })
        .await
    }

    #[tool(
        description = "Explain a derived value: its rule and inputs, recursively down to the facts and the events they came from."
    )]
    async fn folio_explain(&self, Parameters(a): Parameters<KeyArgs>) -> Result<String, String> {
        self.blocking(move |m| {
            match m
                .derive
                .explain(&a.session, &a.key)
                .map_err(|e| e.to_string())?
            {
                Some(t) => Ok(pretty(&t)),
                None => Err(format!("no derived key '{}'", a.key)),
            }
        })
        .await
    }

    #[tool(description = "List all derived values of a session.")]
    async fn folio_list_derived(
        &self,
        Parameters(a): Parameters<SessionArgs>,
    ) -> Result<String, String> {
        self.blocking(move |m| {
            m.derive
                .list(&a.session)
                .map(|v| pretty(&v))
                .map_err(|e| e.to_string())
        })
        .await
    }

    #[tool(description = "List the rules of a session.")]
    async fn folio_list_rules(
        &self,
        Parameters(a): Parameters<SessionArgs>,
    ) -> Result<String, String> {
        self.blocking(move |m| {
            m.derive
                .rules(&a.session)
                .map(|v| pretty(&v))
                .map_err(|e| e.to_string())
        })
        .await
    }

    #[tool(description = "Check every derived value against a from-scratch recompute.")]
    async fn folio_verify(&self, Parameters(a): Parameters<SessionArgs>) -> Result<String, String> {
        self.blocking(move |m| {
            let mm = m.derive.verify(&a.session).map_err(|e| e.to_string())?;
            Ok(if mm.is_empty() {
                "ok: all derived values match".into()
            } else {
                pretty(&mm)
            })
        })
        .await
    }

    #[tool(
        description = "Ingest natural-language events (an LLM extracts facts, entities and rules from them)."
    )]
    async fn folio_ingest(&self, Parameters(a): Parameters<IngestArgs>) -> Result<String, String> {
        let events = a
            .events
            .into_iter()
            .map(|e| EventIn {
                id: e.id,
                text: e.text,
                occurred_at: e.occurred_at,
                source: Some("mcp".into()),
            })
            .collect();
        self.memory
            .ingest(&a.session, events, &IngestOpts::default())
            .await
            .map(|r| pretty(&r))
            .map_err(|e| e.to_string())
    }

    #[tool(
        description = "Answer a question from memory (derived values, current facts, related events)."
    )]
    async fn folio_ask(&self, Parameters(a): Parameters<AskArgs>) -> Result<String, String> {
        self.memory
            .ask(&a.session, &a.question, &AskOpts::default())
            .await
            .map(|r| pretty(&json!({"answer": r.answer, "gathered": r.gathered})))
            .map_err(|e| e.to_string())
    }

    #[tool(
        description = "Hybrid (vector + full-text) recall over facts, derived values, claims, artifacts and documents."
    )]
    async fn folio_recall(&self, Parameters(a): Parameters<RecallArgs>) -> Result<String, String> {
        self.blocking(move |m| {
            let r = folio_context::Recall::new(
                m.graph.clone(),
                m.embedder.clone(),
                m.cfg().recall.rrf_k,
            );
            r.recall(&a.session, &a.query, a.k.unwrap_or(8).clamp(1, 20), None)
                .map(|v| pretty(&v))
                .map_err(|e| e.to_string())
        })
        .await
    }
}

#[tool_handler(
    name = "folio",
    version = "0.1.0",
    instructions = "Folio is a context graph with a Derive engine. Store facts (folio_add_facts) and policies as rules \
(folio_add_rule); derived values stay correct as facts change, including implicit changes like cancellations. \
Read values with folio_get and their provenance with folio_explain. Use a session id per project."
)]
impl ServerHandler for FolioMcp {}

/// Serve over stdio until the client disconnects.
pub async fn serve_stdio(memory: Arc<Memory>) -> std::io::Result<()> {
    let running = FolioMcp::new(memory)
        .serve(rmcp::transport::stdio())
        .await
        .map_err(std::io::Error::other)?;
    running.waiting().await.map_err(std::io::Error::other)?;
    Ok(())
}

/// Streamable-HTTP MCP service to mount in an axum router (at `/mcp`).
pub fn http_service(
    memory: Arc<Memory>,
) -> rmcp::transport::streamable_http_server::StreamableHttpService<
    FolioMcp,
    rmcp::transport::streamable_http_server::session::local::LocalSessionManager,
> {
    rmcp::transport::streamable_http_server::StreamableHttpService::new(
        move || Ok(FolioMcp::new(memory.clone())),
        Arc::new(Default::default()),
        Default::default(),
    )
}
