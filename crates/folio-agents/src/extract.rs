//! Extractor: events → entities, fact ops, and rule specs, as schema-validated JSON.

use std::sync::Arc;

use folio_derive::{FactOp, NewFact, Retraction, RuleSpec};
use folio_llm::{ChatRequest, LlmProvider, Message, Usage};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use crate::{AgentError, Result};

/// One event as the extractor sees it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventRec {
    pub id: String,
    pub text: String,
    pub occurred_at: String,
}

/// What the store already knows, so the extractor reuses names instead of inventing new ones.
#[derive(Debug, Clone, Default)]
pub struct Vocab {
    /// `(predicate, entity_type, example object, count)`.
    pub predicates: Vec<(String, Option<String>, Option<String>, i64)>,
    pub rules: Vec<String>,
    pub entities: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Extraction {
    pub entities: Vec<(String, String)>,
    /// `(event index, op)`.
    pub ops: Vec<(usize, FactOp)>,
    /// `(event index, spec, source text)`.
    pub rules: Vec<(usize, RuleSpec, String)>,
    /// Rejected rule specs with the reason (never executed).
    pub rejected: Vec<String>,
    pub usage: Usage,
}

const INSTRUCTIONS: &str = r#"You extract structured memory from a stream of events for a fact graph.

Return JSON with three arrays:
- "entities": things facts are about: {"name", "type"} (type in PascalCase, e.g. Reservation, Person, Vendor).
- "facts": atomic changes, one per statement:
  {"event": <index of the event>, "op": "assert" | "retract", "subject", "subject_type", "predicate",
   "object" (string, optional), "value_num" (number, optional), "functional" (bool)}
  * predicate: short snake_case verb phrase (has_room, status, costs, assigned_to, located_in).
  * functional=true when the subject holds ONE value for the predicate at a time (status, location, owner,
    price); a new value replaces the old. functional=false for multi-valued relations (has_room, attendee).
  * Use "retract" when an event removes/cancels/undoes something stated before: give the same subject,
    predicate and object as the original fact (object may be omitted to retract all values).
  * Put amounts/quantities in value_num (no units); keep identifiers in object.
  * Money that changed hands (a payment, charge or deposit) is one fact per transaction: subject = who was
    paid, predicate = payment_amount, value_num = the amount, functional=false. A quote or offer is not a
    payment (use quote_amount). A refund or reversal retracts that payment (same subject and predicate).
  * Only record what the event changes. A statement that something is still true, or a request that was
    not acted on, adds no fact. The object of a predicate is always the same kind of thing (has_room
    takes a room number, never a person).
- "rules": standing policies or definitions stated in the events ("groups with 3+ rooms get free breakfast",
  "total spend is the sum of all costs"). Each: {"event", "source_text", "spec"} where spec follows this DSL:
  * aggregate kinds count|sum|min|max|avg|latest|exists over facts:
    {"name": "rooms_booked", "kind": "count", "match": {"predicate": "has_room", "entity_type": "Reservation"},
     "group_by": "subject", "key": "rooms_booked:{subject}"}
    (group_by "none" requires a key without a placeholder, e.g. "total_spend")
  * window: like an aggregate plus "agg" and "days": {"kind": "window", "agg": "count", "days": 30, ...}
  * expr over other derived keys: {"name": "free_breakfast", "kind": "expr",
    "inputs": ["rooms_booked:{subject}"], "expr": "rooms_booked >= 3", "key": "free_breakfast:{subject}"}
    expr may use + - * / == != < <= > >= and or not, numbers and 'strings'; variable names are the input
    key prefixes before ':'.
  Only emit a rule for an explicit policy/definition. An expr rule needs the aggregate rule it reads: emit
  both if neither exists yet. Rules must use the same predicates as the facts.

Reuse existing entity names, predicates and rule names exactly. Do not invent facts that are not stated."#;

pub fn schema() -> Json {
    json!({
        "type": "object",
        "properties": {
            "entities": {"type": "array", "items": {"type": "object", "properties": {
                "name": {"type": "string"}, "type": {"type": "string"}
            }, "required": ["name", "type"]}},
            "facts": {"type": "array", "items": {"type": "object", "properties": {
                "event": {"type": "integer"},
                "op": {"type": "string", "enum": ["assert", "retract"]},
                "subject": {"type": "string"}, "subject_type": {"type": "string"},
                "predicate": {"type": "string"}, "object": {"type": "string"},
                "value_num": {"type": "number"}, "functional": {"type": "boolean"}
            }, "required": ["event", "op", "subject", "predicate"]}},
            "rules": {"type": "array", "items": {"type": "object", "properties": {
                "event": {"type": "integer"}, "source_text": {"type": "string"},
                "spec": folio_derive::spec::json_schema()
            }, "required": ["event", "spec"]}}
        },
        "required": ["entities", "facts", "rules"]
    })
}

fn render_prompt(events: &[EventRec], vocab: &Vocab) -> String {
    let mut s = String::new();
    if !vocab.predicates.is_empty() {
        s.push_str("Known predicates (predicate | subject type | example object | uses):\n");
        for (p, t, o, n) in &vocab.predicates {
            s.push_str(&format!(
                "- {p} | {} | {} | {n}\n",
                t.as_deref().unwrap_or("-"),
                o.as_deref().unwrap_or("-")
            ));
        }
    }
    if !vocab.rules.is_empty() {
        s.push_str("Known rules:\n");
        for r in &vocab.rules {
            s.push_str(&format!("- {r}\n"));
        }
    }
    if !vocab.entities.is_empty() {
        s.push_str("Known entities: ");
        let names: Vec<String> = vocab
            .entities
            .iter()
            .map(|(n, t)| format!("{n} ({t})"))
            .collect();
        s.push_str(&names.join(", "));
        s.push('\n');
    }
    s.push_str("\nEvents:\n");
    for (i, e) in events.iter().enumerate() {
        s.push_str(&format!("[{i}] {} — {}\n", e.occurred_at, e.text));
    }
    s
}

#[derive(Deserialize)]
struct RawFact {
    event: Option<i64>,
    op: Option<String>,
    subject: Option<String>,
    subject_type: Option<String>,
    predicate: Option<String>,
    object: Option<Json>,
    value_num: Option<f64>,
    functional: Option<bool>,
}

fn snake(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().chars() {
        if c.is_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

/// Parse and validate an extractor reply. Bad items are dropped (facts) or rejected (rules).
pub fn parse(reply: &Json, events: &[EventRec]) -> Extraction {
    let mut out = Extraction::default();
    let idx = |v: Option<i64>| {
        v.and_then(|i| usize::try_from(i).ok())
            .filter(|i| *i < events.len())
            .unwrap_or(0)
    };
    for e in reply["entities"].as_array().into_iter().flatten() {
        if let (Some(n), Some(t)) = (e["name"].as_str(), e["type"].as_str())
            && !n.trim().is_empty()
        {
            out.entities
                .push((n.trim().to_string(), t.trim().to_string()));
        }
    }
    for f in reply["facts"].as_array().into_iter().flatten() {
        let Ok(f) = serde_json::from_value::<RawFact>(f.clone()) else {
            continue;
        };
        let (Some(subject), Some(predicate)) = (f.subject, f.predicate) else {
            continue;
        };
        let predicate = snake(&predicate);
        if subject.trim().is_empty() || predicate.is_empty() {
            continue;
        }
        let object = match f.object {
            Some(Json::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
            Some(Json::Number(n)) => Some(n.to_string()),
            _ => None,
        };
        let i = idx(f.event);
        let ev = &events[i];
        let op = if f.op.as_deref() == Some("retract") {
            FactOp::Retract(Retraction {
                subject: subject.trim().into(),
                predicate,
                object,
                valid_from: Some(ev.occurred_at.clone()),
                source: Some(ev.id.clone()),
            })
        } else {
            FactOp::Assert(NewFact {
                subject: subject.trim().into(),
                predicate,
                object,
                value_num: f.value_num,
                entity_type: f.subject_type.filter(|t| !t.trim().is_empty()),
                valid_from: Some(ev.occurred_at.clone()),
                confidence: None,
                functional: f.functional.unwrap_or(false),
                source: Some(ev.id.clone()),
            })
        };
        out.ops.push((i, op));
    }
    for r in reply["rules"].as_array().into_iter().flatten() {
        let i = idx(r["event"].as_i64());
        match RuleSpec::from_json(&r["spec"]) {
            Ok(spec) => {
                let src = r["source_text"]
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| events[i].text.clone());
                out.rules.push((i, spec, src));
            }
            Err(e) => {
                tracing::warn!(error = %e, "rejected extracted rule");
                out.rejected.push(format!("{e}: {}", r["spec"]));
            }
        }
    }
    out
}

/// Extract from one batch of events.
pub async fn extract(
    llm: &Arc<dyn LlmProvider>,
    events: &[EventRec],
    vocab: &Vocab,
) -> Result<Extraction> {
    let span = tracing::info_span!("folio.extract", events = events.len());
    let _g = span.enter();
    let req = ChatRequest::new(vec![
        Message::system(INSTRUCTIONS),
        Message::user(render_prompt(events, vocab)),
    ])
    .with_json_schema(schema());
    let resp = llm.chat(req).await?;
    let reply = resp
        .json()
        .map_err(|e| AgentError::BadOutput(format!("extractor returned invalid JSON: {e}")))?;
    let mut out = parse(&reply, events);
    out.usage = resp.usage;
    Ok(out)
}
