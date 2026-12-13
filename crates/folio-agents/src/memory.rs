//! Memory mode: ingest timestamped events (extract facts/rules into the graph, Derive keeps
//! computed values current) and answer questions from the graph.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use arc_swap::ArcSwap;
use tokio::sync::broadcast;

use folio_core::{Config, Role};
use folio_derive::{Derive, Kind};
use folio_graph::store::blocking;
use folio_graph::{Graph, Label, SearchOpts, SharedEmbedder, hybrid_search};
use folio_llm::{ChatRequest, Llm, Message};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use crate::Result;
use crate::extract::{self, EventRec, Vocab};

/// An input event (memory API / `folio ingest` JSONL line).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventIn {
    #[serde(default)]
    pub id: Option<String>,
    pub text: String,
    /// RFC 3339; defaults to now.
    #[serde(default, alias = "timestamp", alias = "time")]
    pub occurred_at: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone)]
pub struct IngestOpts {
    /// Ablation switch: extract rules from text.
    pub extract_rules: bool,
    /// Only store the events; extract later with [`Memory::build`] (or on the next query).
    pub defer: bool,
}

impl Default for IngestOpts {
    fn default() -> Self {
        Self {
            extract_rules: true,
            defer: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct IngestReport {
    pub events: usize,
    pub batches: usize,
    pub facts: usize,
    pub superseded: usize,
    pub rules_added: Vec<String>,
    pub rules_rejected: Vec<String>,
    pub derived_changed: usize,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

#[derive(Debug, Clone)]
pub struct AskOpts {
    /// Ablation switch: include derived values in the answer context.
    pub use_derived: bool,
    /// Evaluate window rules and "current" at this time (default: latest event).
    pub as_of: Option<String>,
    /// Ablation override of `context.compiler` (`false` = raw top-k context).
    pub compiler: Option<bool>,
    /// Ablation override of `recall.proactive` (`false` = no entity expansion).
    pub proactive: Option<bool>,
}

impl Default for AskOpts {
    fn default() -> Self {
        Self {
            use_derived: true,
            as_of: None,
            compiler: None,
            proactive: None,
        }
    }
}

/// Live events for the website: `{kind, session, data, at}`.
pub type Bus = broadcast::Sender<Json>;

#[derive(Debug, Clone, Serialize)]
pub struct Answer {
    pub answer: String,
    /// Nodes put in front of the answer model: `{id, label, text}`; derived items carry `tree`.
    pub gathered: Vec<Json>,
    pub tokens_used: u64,
    pub latency_ms: u64,
    pub context_chars: usize,
}

/// One retrieved evidence item (memory API `/retrieve`).
#[derive(Debug, Clone, Serialize)]
pub struct Evidence {
    pub id: String,
    /// `derived` | `fact` | `event`.
    pub kind: String,
    pub text: String,
    /// External ids of the source events, as ingested.
    pub source_event_ids: Vec<String>,
    pub score: f64,
}

const MAX_DERIVED_INLINE: usize = 60;
const MAX_ENTITY_FACTS: usize = 40;

pub struct Memory {
    pub graph: Graph,
    pub derive: Arc<Derive>,
    pub embedder: SharedEmbedder,
    cfg: ArcSwap<Config>,
    llm: ArcSwap<Llm>,
    pub bus: Bus,
}

impl Memory {
    pub fn new(cfg: Arc<Config>, graph: Graph, embedder: SharedEmbedder, llm: Arc<Llm>) -> Self {
        let derive = Arc::new(Derive::new(graph.clone(), Some(embedder.clone())));
        Self {
            graph,
            derive,
            embedder,
            cfg: ArcSwap::new(cfg),
            llm: ArcSwap::new(llm),
            bus: broadcast::channel(4096).0,
        }
    }

    /// Open the configured store, embedder and models.
    pub fn from_config(cfg: Arc<Config>) -> Result<Self> {
        let graph = Graph::open(&cfg.storage.db, cfg.embeddings.dims)?;
        let embedder = folio_graph::embed::from_config(&cfg.embeddings)?;
        let llm = Arc::new(Llm::from_config(&cfg, None)?);
        Ok(Self::new(cfg, graph, embedder, llm))
    }

    /// Share another memory's live event channel (the demo runs on its own config and models).
    pub fn with_bus(mut self, bus: Bus) -> Self {
        self.bus = bus;
        self
    }

    /// Current configuration (a snapshot: a later settings change does not affect it).
    pub fn cfg(&self) -> Arc<Config> {
        self.cfg.load_full()
    }

    /// Current models (a snapshot).
    pub fn llm(&self) -> Arc<Llm> {
        self.llm.load_full()
    }

    /// Hot-swap the configuration and rebuild the models from it. Storage and embedding
    /// settings only take effect after a restart (the store and embedder stay open).
    pub fn set_config(&self, cfg: Config) -> Result<()> {
        let llm = Arc::new(Llm::from_config(&cfg, None)?);
        self.cfg.store(Arc::new(cfg));
        self.llm.store(llm);
        Ok(())
    }

    /// Rebuild the models from the current configuration (after "Reload .env").
    pub fn reload_llm(&self) -> Result<()> {
        let llm = Arc::new(Llm::from_config(&self.cfg(), None)?);
        self.llm.store(llm);
        Ok(())
    }

    /// Publish a live event (no-op when nobody listens).
    pub fn emit(&self, kind: &str, session: Option<&str>, data: Json) {
        let _ = self.bus.send(json!({
            "kind": kind, "session": session, "data": data, "at": folio_core::now_rfc3339(),
        }));
    }

    pub async fn ensure_session(&self, session: &str) -> Result<()> {
        self.graph
            .query(
                "MERGE (s:Session {id: $id}) ON CREATE SET s.title = $id, s.created_at = $t, \
                 s.status = 'memory', s.session = $id",
                json!({"id": session, "t": folio_core::now_rfc3339()}),
            )
            .await?;
        Ok(())
    }

    /// Store events; unless `opts.defer`, extract them right away (see [`Memory::build`]).
    pub async fn ingest(
        &self,
        session: &str,
        events: Vec<EventIn>,
        opts: &IngestOpts,
    ) -> Result<IngestReport> {
        let span = tracing::info_span!("folio.ingest", session, events = events.len());
        let _g = span.enter();
        self.ensure_session(session).await?;
        let now = folio_core::now_rfc3339();
        let mut recs: Vec<(String, String, String, String, Option<String>)> = events
            .into_iter()
            .map(|e| {
                let ext = e.id.unwrap_or_else(|| folio_core::new_id("e"));
                let at = e
                    .occurred_at
                    .map(|t| folio_core::normalize_time(&t))
                    .unwrap_or_else(|| now.clone());
                // Node ids are namespaced so the same external id can exist in many sessions.
                (format!("{session}::{ext}"), ext, e.text, at, e.source)
            })
            .collect();
        recs.sort_by(|a, b| a.3.cmp(&b.3));
        let n = recs.len();
        let texts: Vec<String> = recs.iter().map(|r| r.2.clone()).collect();
        let vecs = folio_graph::embed::embed_async(self.embedder.clone(), texts).await?;
        let (g, s) = (self.graph.clone(), session.to_string());
        blocking(move || {
            g.write_sync(|tx| {
                for ((id, ext, text, at, src), v) in recs.iter().zip(&vecs) {
                    tx.run(
                        "MERGE (e:Event {id: $id}) ON CREATE SET e.session = $s, e.ext_id = $ext, e.text = $text, \
                         e.occurred_at = $at, e.source = $src, e.embedding = $v, e.created_at = $at, e.extracted = false \
                         WITH e MATCH (ss:Session {id: $s}) MERGE (e)-[:IN_SESSION]->(ss)",
                        json!({"id": id, "ext": ext, "s": s, "text": text, "at": at, "src": src, "v": v}),
                    )?;
                }
                Ok::<_, folio_graph::GraphError>(())
            })
        })
        .await?;
        if opts.defer {
            return Ok(IngestReport {
                events: n,
                ..Default::default()
            });
        }
        self.emit(
            "ingested",
            Some(session),
            json!({"events": n, "stage": "stored"}),
        );
        let mut rep = self.build(session, opts).await?;
        rep.events = n;
        Ok(rep)
    }

    /// Extract every not-yet-extracted event of the session, in time order and in batches of
    /// `extract.batch_size`. Resumable: each batch is marked extracted once applied.
    pub async fn build(&self, session: &str, opts: &IngestOpts) -> Result<IngestReport> {
        let mut report = IngestReport::default();
        let rows = self
            .graph
            .query(
                "MATCH (e:Event {session: $s}) WHERE e.extracted = false \
                 RETURN e.id AS id, e.text AS text, e.occurred_at AS t ORDER BY t, id",
                json!({"s": session}),
            )
            .await?;
        let events: Vec<EventRec> = rows
            .iter()
            .map(|r| EventRec {
                id: r["id"].as_str().unwrap_or_default().into(),
                text: r["text"].as_str().unwrap_or_default().into(),
                occurred_at: r["t"].as_str().unwrap_or_default().into(),
            })
            .collect();
        if events.is_empty() {
            return Ok(report);
        }
        let span = tracing::info_span!("folio.memory.build", session, events = events.len());
        let _g = span.enter();
        let extractor = self.llm().role(Role::Extractor);
        let cfg = self.cfg();
        let total_batches = events.len().div_ceil(cfg.extract.batch_size.max(1));
        for chunk in events.chunks(cfg.extract.batch_size.max(1)) {
            report.batches += 1;
            self.emit(
                "progress",
                Some(session),
                json!({"stage": "extract", "batch": report.batches, "of": total_batches,
                       "message": format!("extracting batch {}/{total_batches}", report.batches)}),
            );
            let vocab = self.vocab(session).await?;
            let ext = extract::extract(&extractor, chunk, &vocab).await?;
            report.tokens_in += ext.usage.input_tokens;
            report.tokens_out += ext.usage.output_tokens;
            report.rules_rejected.extend(ext.rejected.clone());
            let names: Vec<String> = ext.entities.iter().map(|(n, _)| n.clone()).collect();
            let name_vecs = folio_graph::embed::embed_async(self.embedder.clone(), names).await?;
            let batch_now = chunk.last().map(|e| e.occurred_at.clone());
            let (d, s, chunk, extract_rules) = (
                self.derive.clone(),
                session.to_string(),
                chunk.to_vec(),
                opts.extract_rules,
            );
            let r = blocking(move || -> folio_graph::Result<IngestReport> {
                let mut r = IngestReport::default();
                let g = d.graph();
                for ((name, ty), v) in ext.entities.iter().zip(&name_vecs) {
                    g.query_sync(
                        "MERGE (e:Entity {session: $s, name: $n}) ON CREATE SET e.id = $id, e.type = $t, \
                         e.text = $n, e.embedding = $v, e.created_at = $at \
                         WITH e MATCH (ss:Session {id: $s}) MERGE (e)-[:IN_SESSION]->(ss)",
                        json!({"s": s, "n": name, "t": ty, "v": v, "id": folio_core::new_id("ent"),
                               "at": folio_core::now_rfc3339()}),
                    )?;
                }
                d.set_now(batch_now);
                if extract_rules {
                    for (i, spec, src) in &ext.rules {
                        let name = spec.name.clone();
                        match d.add_rule(&s, spec.clone(), Some(src), Some(&chunk[*i].id)) {
                            Ok(rep) => {
                                r.rules_added.push(name);
                                r.derived_changed += rep.changed.len();
                            }
                            Err(e) => r.rules_rejected.push(format!("{name}: {e}")),
                        }
                    }
                }
                let ops: Vec<_> = ext.ops.iter().map(|(_, op)| op.clone()).collect();
                let rep = d.apply(&s, &ops).map_err(|e| folio_graph::GraphError::Invalid(e.to_string()))?;
                r.facts += rep.facts.len();
                r.superseded += rep.superseded;
                r.derived_changed += rep.changed.len();
                g.query_sync(
                    "UNWIND $ids AS fid MATCH (f:Fact {id: fid}) \
                     MATCH (e:Entity {session: $s, name: f.subject}) MERGE (f)-[:ABOUT]->(e)",
                    json!({"ids": rep.facts, "s": s}),
                )?;
                g.query_sync(
                    "UNWIND $ids AS fid MATCH (f:Fact {id: fid})-[:EXTRACTED_FROM]->(ev:Event) \
                     MATCH (e:Entity {session: $s, name: f.subject}) MERGE (ev)-[:MENTIONS]->(e)",
                    json!({"ids": rep.facts, "s": s}),
                )?;
                let ids: Vec<&str> = chunk.iter().map(|e| e.id.as_str()).collect();
                g.query_sync(
                    "UNWIND $ids AS eid MATCH (e:Event {id: eid}) SET e.extracted = true",
                    json!({"ids": ids}),
                )?;
                Ok(r)
            })
            .await?;
            report.facts += r.facts;
            report.superseded += r.superseded;
            report.derived_changed += r.derived_changed;
            self.emit(
                "ingested",
                Some(session),
                json!({"stage": "extracted", "batch": report.batches, "of": total_batches, "facts": r.facts,
                       "superseded": r.superseded, "rules": r.rules_added, "derived_changed": r.derived_changed}),
            );
            if !r.rules_added.is_empty() {
                self.emit("rule", Some(session), json!({"added": r.rules_added}));
            }
            if r.derived_changed > 0 {
                self.emit(
                    "derived",
                    Some(session),
                    json!({"count": r.derived_changed}),
                );
            }
            report.rules_added.extend(r.rules_added);
            report.rules_rejected.extend(r.rules_rejected);
        }
        self.graph.checkpoint()?;
        Ok(report)
    }

    /// Names already in the store, fed to the extractor for consistency.
    pub async fn vocab(&self, session: &str) -> Result<Vocab> {
        let p = json!({"s": session});
        let preds = self
            .graph
            .query(
                "MATCH (f:Fact {session: $s}) WHERE f.negated = false \
                 WITH f.predicate AS p, collect(f.entity_type) AS ts, collect(f.object) AS os, count(*) AS n \
                 RETURN p, ts[0] AS t, os[0] AS o, n ORDER BY n DESC, p LIMIT 60",
                p.clone(),
            )
            .await?;
        let ents = self
            .graph
            .query(
                "MATCH (e:Entity {session: $s}) RETURN e.name AS n, e.type AS t ORDER BY e.created_at DESC, e.name LIMIT 80",
                p,
            )
            .await?;
        let (d, s) = (self.derive.clone(), session.to_string());
        let rules = blocking(move || {
            d.rules(&s)
                .map_err(|e| folio_graph::GraphError::Invalid(e.to_string()))
        })
        .await?;
        Ok(Vocab {
            predicates: preds
                .iter()
                .map(|r| {
                    (
                        r["p"].as_str().unwrap_or_default().to_string(),
                        r["t"].as_str().map(String::from),
                        r["o"].as_str().map(String::from),
                        r["n"].as_i64().unwrap_or(0),
                    )
                })
                .collect(),
            rules: rules
                .iter()
                .map(|r| serde_json::to_string(r).unwrap_or_default())
                .collect(),
            entities: ents
                .iter()
                .filter_map(|r| {
                    Some((
                        r["n"].as_str()?.to_string(),
                        r["t"].as_str().unwrap_or("").to_string(),
                    ))
                })
                .collect(),
        })
    }

    /// Answer a question from memory.
    pub async fn ask(&self, session: &str, question: &str, opts: &AskOpts) -> Result<Answer> {
        let started = Instant::now();
        let span = tracing::info_span!("folio.memory.ask", session);
        let _g = span.enter();
        self.build(session, &IngestOpts::default()).await?;
        let p = json!({"s": session});
        let now = match &opts.as_of {
            Some(t) => folio_core::normalize_time(t),
            None => self
                .graph
                .query(
                    "MATCH (e:Event {session: $s}) RETURN max(e.occurred_at) AS t",
                    p.clone(),
                )
                .await?
                .first()
                .and_then(|r| r["t"].as_str().map(String::from))
                .unwrap_or_else(folio_core::now_rfc3339),
        };
        let qv = folio_graph::embed::embed_async(self.embedder.clone(), vec![question.to_string()])
            .await?
            .pop()
            .unwrap_or_default();

        let cfg = self.cfg();
        let compiler = opts.compiler.unwrap_or(cfg.context.compiler);
        let proactive = opts.proactive.unwrap_or(cfg.recall.proactive);
        let (d, s, q, k, rrf, use_derived, now2) = (
            self.derive.clone(),
            session.to_string(),
            question.to_string(),
            cfg.recall.k,
            cfg.recall.rrf_k,
            opts.use_derived,
            now.clone(),
        );
        let as_of = opts.as_of.as_ref().map(|_| now.clone());
        let ctx = blocking(move || -> folio_graph::Result<(String, Vec<Json>)> {
            let g = d.graph().clone();
            let mut gathered = Vec::new();
            let mut out = format!("Current time: {now2}\n\n");
            if use_derived {
                d.set_now(Some(now2.clone()));
                d.recompute(&s, |r| r.kind == Kind::Window)
                    .map_err(|e| folio_graph::GraphError::Invalid(e.to_string()))?;
            }
            let mut labels = vec![Label::Fact, Label::Event];
            if use_derived {
                labels.push(Label::Derived);
            }
            let mut so = SearchOpts::new(&labels, k * 2).session(s.clone());
            so.rrf_k = rrf;
            let hits = hybrid_search(&g, &q, &qv, &so)?;

            if !compiler {
                // Ablation: raw top-k hits in score order, no sections, no expansion.
                out.push_str("## Retrieved items\n");
                for h in hits.iter().take(k * 2) {
                    out.push_str(&format!("- {}\n", h.text));
                    gathered.push(json!({"label": h.label.as_str(), "id": h.id, "text": h.text}));
                }
                return Ok((out, gathered));
            }

            if use_derived {
                let all = d.list(&s).map_err(|e| folio_graph::GraphError::Invalid(e.to_string()))?;
                let hit_ids: BTreeSet<&str> =
                    hits.iter().filter(|h| h.label == Label::Derived).map(|h| h.text.as_str()).collect();
                let chosen: Vec<&Json> = if all.len() <= MAX_DERIVED_INLINE {
                    all.iter().collect()
                } else {
                    all.iter()
                        .filter(|x| hit_ids.iter().any(|t| t.starts_with(x["key"].as_str().unwrap_or("\u{0}"))))
                        .collect()
                };
                // A question about a past time gets the values computed from the facts valid then.
                let past = match &as_of {
                    Some(t) => Some(d.values_at(&s, Some(t)).map_err(|e| folio_graph::GraphError::Invalid(e.to_string()))?),
                    None => None,
                };
                if !chosen.is_empty() {
                    let rules = d.rules(&s).map_err(|e| folio_graph::GraphError::Invalid(e.to_string()))?;
                    if let (Some(past), Some(t)) = (&past, &as_of) {
                        out.push_str(&format!(
                            "## Derived values as of {t} (computed by rules from the facts valid at that time; authoritative for this question)\n"
                        ));
                        for x in &chosen {
                            let key = x["key"].as_str().unwrap_or_default();
                            let Some(v) = past.get(key) else { continue };
                            let rule = rules.iter().find(|r| Some(r.name.as_str()) == x["rule"].as_str());
                            let how = rule
                                .map(|r| r.description.clone().unwrap_or_else(|| describe(r)))
                                .unwrap_or_default();
                            out.push_str(&format!("- {key} = {v}  [{how}]\n"));
                            gathered.push(json!({"label": "Derived", "key": key, "value": v, "as_of": t}));
                        }
                    } else {
                        out.push_str("## Derived values (computed by rules from the current facts; authoritative)\n");
                    }
                    for x in chosen.into_iter().filter(|_| past.is_none()) {
                        let rule = rules.iter().find(|r| Some(r.name.as_str()) == x["rule"].as_str());
                        let how = rule
                            .map(|r| r.description.clone().unwrap_or_else(|| describe(r)))
                            .unwrap_or_default();
                        out.push_str(&format!("- {} = {}  [{how}]\n", x["key"].as_str().unwrap_or(""), x["value"]));
                        let key = x["key"].as_str().unwrap_or_default();
                        let tree = d.explain(&s, key).ok().flatten();
                        gathered.push(json!({"label": "Derived", "key": key, "value": x["value"], "tree": tree}));
                    }
                    out.push('\n');
                }
            }

            // Current facts about entities named in the question, then fact/event hits.
            let ql = q.to_lowercase();
            let ents = g.query_sync("MATCH (e:Entity {session: $s}) RETURN e.name AS n", json!({"s": s}))?;
            let named: Vec<String> = if proactive {
                ents.iter()
                    .filter_map(|r| r["n"].as_str())
                    .filter(|n| n.len() > 1 && ql.contains(&n.to_lowercase()))
                    .map(String::from)
                    .collect()
            } else {
                Vec::new()
            };
            let mut facts = g.query_sync(
                "MATCH (f:Fact {session: $s}) WHERE f.subject IN $names AND f.negated = false \
                 RETURN f.id AS id, f.text AS text, f.valid_from AS t, f.active AS active, f.valid_to AS until, f.negated AS neg \
                 ORDER BY f.valid_from LIMIT $lim",
                json!({"s": s, "names": named, "lim": MAX_ENTITY_FACTS as i64}),
            )?;
            let fact_hits: Vec<String> =
                hits.iter().filter(|h| h.label == Label::Fact).map(|h| h.id.clone()).collect();
            facts.extend(g.query_sync(
                "UNWIND $ids AS fid MATCH (f:Fact {id: fid}) \
                 RETURN f.id AS id, f.text AS text, f.valid_from AS t, f.active AS active, f.valid_to AS until, \
                 f.negated AS neg",
                json!({"ids": fact_hits}),
            )?);
            let mut seen = BTreeSet::new();
            facts.retain(|f| seen.insert(f["id"].as_str().unwrap_or_default().to_string()));
            facts.sort_by(|a, b| a["t"].as_str().cmp(&b["t"].as_str()));
            // A question about a past time sees only what was known then.
            let after = |t: &Json| as_of.as_deref().is_some_and(|a| t.as_str().is_some_and(|t| t > a));
            facts.retain(|f| !after(&f["t"]));
            if !facts.is_empty() {
                out.push_str("## Facts (current unless marked superseded)\n");
                for f in &facts {
                    let t = f["t"].as_str().unwrap_or("");
                    let mark = if f["neg"].as_bool() == Some(true) {
                        " (retraction)".to_string()
                    } else if f["active"].as_bool() == Some(false) && !after(&f["until"]) {
                        format!(" (superseded {})", f["until"].as_str().unwrap_or(""))
                    } else {
                        String::new()
                    };
                    out.push_str(&format!("- [{}]{mark} {}\n", short(t), f["text"].as_str().unwrap_or("")));
                    gathered.push(json!({"label": "Fact", "id": f["id"], "text": f["text"]}));
                }
                out.push('\n');
            }
            let ev_ids: Vec<String> = hits.iter().filter(|h| h.label == Label::Event).map(|h| h.id.clone()).collect();
            let evs = g.query_sync(
                "UNWIND $ids AS eid MATCH (e:Event {id: eid}) RETURN e.id AS id, e.text AS text, e.occurred_at AS t ORDER BY t",
                json!({"ids": ev_ids}),
            )?;
            if !evs.is_empty() {
                out.push_str("## Related events\n");
                for e in evs.iter().filter(|e| !after(&e["t"])) {
                    out.push_str(&format!("- [{}] {}\n", short(e["t"].as_str().unwrap_or("")), e["text"].as_str().unwrap_or("")));
                    gathered.push(json!({"label": "Event", "id": e["id"], "text": e["text"]}));
                }
            }
            Ok((out, gathered))
        })
        .await?;
        let (context, gathered) = ctx;

        let req = ChatRequest::new(vec![
            Message::system(
                "You answer questions from a memory graph. Derived values are computed by explicit rules from the \
                 current facts and are authoritative: prefer them over recounting events yourself. Facts marked \
                 superseded are no longer true. Answer concisely (a value or one or two sentences). If the memory \
                 does not contain the answer, say you don't know.",
            ),
            Message::user(format!("{context}\nQuestion: {question}")),
        ]);
        let resp = self.llm().role(Role::Answer).chat(req).await?;
        Ok(Answer {
            answer: resp.text.trim().to_string(),
            gathered,
            tokens_used: resp.usage.input_tokens + resp.usage.output_tokens,
            latency_ms: started.elapsed().as_millis() as u64,
            context_chars: context.len(),
        })
    }

    /// Benchmark retrieval: ranked evidence items, each mapped to source event ids (external
    /// ids as ingested). Derived values come first, then facts, then raw events.
    pub async fn retrieve(
        &self,
        session: &str,
        question: &str,
        opts: &AskOpts,
        top_k: usize,
    ) -> Result<Vec<Evidence>> {
        self.build(session, &IngestOpts::default()).await?;
        let span = tracing::info_span!("folio.memory.retrieve", session, top_k);
        let _g = span.enter();
        let now = match &opts.as_of {
            Some(t) => folio_core::normalize_time(t),
            None => self
                .graph
                .query(
                    "MATCH (e:Event {session: $s}) RETURN max(e.occurred_at) AS t",
                    json!({"s": session}),
                )
                .await?
                .first()
                .and_then(|r| r["t"].as_str().map(String::from))
                .unwrap_or_else(folio_core::now_rfc3339),
        };
        let qv = folio_graph::embed::embed_async(self.embedder.clone(), vec![question.to_string()])
            .await?
            .pop()
            .unwrap_or_default();
        let cfg = self.cfg();
        let compiler = opts.compiler.unwrap_or(cfg.context.compiler);
        let proactive = opts.proactive.unwrap_or(cfg.recall.proactive);
        let (d, s, q, rrf, use_derived) = (
            self.derive.clone(),
            session.to_string(),
            question.to_string(),
            cfg.recall.rrf_k,
            opts.use_derived,
        );
        let items = blocking(move || -> folio_graph::Result<Vec<Evidence>> {
            let inv = |e: folio_derive::DeriveError| folio_graph::GraphError::Invalid(e.to_string());
            let g = d.graph().clone();
            let mut out: Vec<Evidence> = Vec::new();
            let k = top_k.max(1);
            if use_derived {
                d.set_now(Some(now.clone()));
                d.recompute(&s, |r| r.kind == Kind::Window).map_err(inv)?;
            }
            // Ablation `compiler = false`: no derived-first section; derived values compete in the
            // plain hybrid search below like any other item.
            if use_derived && compiler {
                // Derived values: named in the question (group / key overlap) first, then by search.
                let ql = q.to_lowercase();
                let all = d.list(&s).map_err(inv)?;
                let rules = d.rules(&s).map_err(inv)?;
                let mut so = SearchOpts::new(&[Label::Derived], k).session(s.clone());
                so.rrf_k = rrf;
                let hits = hybrid_search(&g, &q, &qv, &so)?;
                let mut ranked: Vec<(f64, &Json)> = all
                    .iter()
                    .filter_map(|x| {
                        let key = x["key"].as_str()?;
                        let grp = key.split_once(':').map(|(_, g)| g.to_lowercase()).unwrap_or_default();
                        let name = key.split(':').next().unwrap_or(key).replace('_', " ");
                        let mut sc = 0.0;
                        // Ablation `proactive = false`: no boost for entities/keys named in the question.
                        if proactive && !grp.is_empty() && ql.contains(&grp) {
                            sc += 2.0;
                        }
                        if proactive && ql.contains(&name) {
                            sc += 1.0;
                        }
                        if let Some(h) = hits.iter().find(|h| h.text.starts_with(&format!("{key} ="))) {
                            sc += 1.0 + h.score * 10.0;
                        }
                        (sc > 0.0).then_some((sc, x))
                    })
                    .collect();
                ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
                for (sc, x) in ranked.into_iter().take(k.div_ceil(2)) {
                    let key = x["key"].as_str().unwrap_or_default();
                    let rule = rules.iter().find(|r| Some(r.name.as_str()) == x["rule"].as_str());
                    let how = rule.map(|r| r.description.clone().unwrap_or_else(|| describe(r))).unwrap_or_default();
                    let ev = g.query_sync(
                        "MATCH (d:Derived {session: $s, key: $k}) \
                         OPTIONAL MATCH (d)-[:DERIVED_FROM]->+(f:Fact) WITH d, collect(DISTINCT f) AS fs \
                         OPTIONAL MATCH (d)-[:COMPUTED_BY]->(:Rule)-[:EXTRACTED_FROM]->(re:Event) \
                         WITH fs, collect(DISTINCT re.ext_id) AS rule_ev \
                         UNWIND (CASE WHEN size(fs) = 0 THEN [null] ELSE fs END) AS f \
                         OPTIONAL MATCH (f)-[:EXTRACTED_FROM]->(e:Event) \
                         OPTIONAL MATCH (x:Fact {session: $s, subject: f.subject, predicate: f.predicate}) \
                         WHERE x.negated = true \
                         OPTIONAL MATCH (x)-[:EXTRACTED_FROM]->(xe:Event) \
                         RETURN collect(DISTINCT e.ext_id) AS direct, rule_ev, collect(DISTINCT xe.ext_id) AS retractions",
                        json!({"s": s, "k": key}),
                    )?;
                    let mut ids: Vec<String> = Vec::new();
                    if let Some(r) = ev.first() {
                        for col in ["direct", "retractions", "rule_ev"] {
                            for v in r[col].as_array().into_iter().flatten() {
                                if let Some(id) = v.as_str()
                                    && !ids.iter().any(|x| x == id)
                                {
                                    ids.push(id.to_string());
                                }
                            }
                        }
                    }
                    out.push(Evidence {
                        id: format!("derived:{key}"),
                        kind: "derived".into(),
                        text: format!("Derived value (computed from the event history as of {}): {key} = {}  [{how}]", short(&now), x["value"]),
                        source_event_ids: ids,
                        score: sc,
                    });
                }
            }
            // Facts and events by hybrid search (and derived values when the compiler is off).
            let labels: &[Label] = if use_derived && !compiler {
                &[Label::Derived, Label::Fact, Label::Event]
            } else {
                &[Label::Fact, Label::Event]
            };
            let mut so = SearchOpts::new(labels, k * 2).session(s.clone());
            so.rrf_k = rrf;
            for h in hybrid_search(&g, &q, &qv, &so)? {
                if out.len() >= k {
                    break;
                }
                let rows = if h.label == Label::Derived {
                    g.query_sync(
                        "MATCH (d:Derived {id: $id}) OPTIONAL MATCH (d)-[:DERIVED_FROM]->+(f:Fact) \
                         OPTIONAL MATCH (f)-[:EXTRACTED_FROM]->(e:Event) \
                         RETURN d.text AS text, d.computed_at AS t, true AS active, false AS neg, null AS until, \
                         collect(DISTINCT e.ext_id) AS ev",
                        json!({"id": h.id}),
                    )?
                } else if h.label == Label::Fact {
                    g.query_sync(
                        "MATCH (f:Fact {id: $id}) OPTIONAL MATCH (f)-[:EXTRACTED_FROM]->(e:Event) \
                         RETURN f.text AS text, f.valid_from AS t, f.active AS active, f.negated AS neg, \
                         f.valid_to AS until, collect(e.ext_id) AS ev",
                        json!({"id": h.id}),
                    )?
                } else {
                    g.query_sync(
                        "MATCH (e:Event {id: $id}) RETURN e.text AS text, e.occurred_at AS t, true AS active, \
                         false AS neg, null AS until, [e.ext_id] AS ev",
                        json!({"id": h.id}),
                    )?
                };
                let Some(r) = rows.first() else { continue };
                let ids: Vec<String> = r["ev"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
                if ids.is_empty() || out.iter().any(|o| o.kind == "event" && o.source_event_ids == ids && h.label == Label::Event) {
                    continue;
                }
                let mark = if r["neg"].as_bool() == Some(true) {
                    " (retraction)".to_string()
                } else if r["active"].as_bool() == Some(false) {
                    format!(" (superseded {})", short(r["until"].as_str().unwrap_or("")))
                } else {
                    String::new()
                };
                let kind = match h.label {
                    Label::Derived => "derived",
                    Label::Fact => "fact",
                    _ => "event",
                };
                out.push(Evidence {
                    id: h.id.clone(),
                    kind: kind.into(),
                    text: format!("[{}]{mark} {}", short(r["t"].as_str().unwrap_or("")), r["text"].as_str().unwrap_or("")),
                    source_event_ids: ids,
                    score: h.score,
                });
            }
            out.truncate(k);
            Ok(out)
        })
        .await?;
        Ok(items)
    }

    /// Delete everything in a session (memory API reset).
    pub async fn reset(&self, session: &str) -> Result<()> {
        let p = json!({"s": session});
        self.graph
            .query("MATCH (n {session: $s}) DETACH DELETE n", p.clone())
            .await?;
        self.graph
            .query("MATCH (n:Session {id: $s}) DETACH DELETE n", p)
            .await?;
        self.emit("reset", Some(session), json!({}));
        Ok(())
    }
}

fn short(t: &str) -> &str {
    t.get(..16).unwrap_or(t)
}

/// One-line description of a rule for the answer context.
pub fn describe(r: &folio_derive::RuleSpec) -> String {
    match (&r.match_, &r.expr) {
        (_, Some(e)) => format!("{} = {e}", r.name),
        (Some(m), _) => {
            let kind = match (r.kind, r.agg) {
                (Kind::Window, Some(a)) => {
                    format!("{a:?} over last {} days", r.days.unwrap_or(0.0)).to_lowercase()
                }
                (k, _) => format!("{k:?}").to_lowercase(),
            };
            format!(
                "{kind} of active '{}' facts per {:?}",
                m.predicate, r.group_by
            )
            .to_lowercase()
        }
        _ => r.name.clone(),
    }
}
