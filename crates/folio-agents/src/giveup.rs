//! Give-up detector (SPEC §10.2): keyword heuristics first; the cheap CLASSIFIER model is asked
//! only when the heuristics are unsure (or `finish` comes with low confidence), so free-tier
//! usage stays low.

use std::sync::Arc;

use folio_llm::{ChatRequest, LlmProvider, Message};
use serde::Serialize;
use serde_json::json;

/// First-pass verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Heuristic {
    Yes,
    No,
    Unsure,
}

/// Phrases that clearly mean "I give up / could not find it".
const STRONG: &[&str] = &[
    "could not find",
    "couldn't find",
    "can't find",
    "cannot find",
    "unable to find",
    "unable to determine",
    "unable to locate",
    "no information",
    "not enough information",
    "insufficient information",
    "i don't know",
    "i do not know",
    "cannot determine",
    "can't determine",
    "no relevant",
    "give up",
    "giving up",
    "not possible to answer",
];

/// Hedges that may or may not mean the agent stopped trying.
const WEAK: &[&str] = &[
    "not sure",
    "unclear",
    "it seems",
    "it appears",
    "might be",
    "may be",
    "possibly",
    "probably",
    "doesn't mention",
    "does not mention",
    "not available",
    "not specified",
    "unable to",
    "limited information",
    "i assume",
    "presumably",
];

/// Keyword heuristics over an assistant message.
pub fn heuristic(text: &str) -> Heuristic {
    let t = text.to_lowercase();
    if t.trim().is_empty() {
        return Heuristic::Unsure;
    }
    if STRONG.iter().any(|p| t.contains(p)) {
        return Heuristic::Yes;
    }
    if WEAK.iter().any(|p| t.contains(p)) {
        return Heuristic::Unsure;
    }
    Heuristic::No
}

/// Back-compat helper: heuristic alone says "gave up".
pub fn looks_like_giveup(text: &str) -> bool {
    heuristic(text) == Heuristic::Yes
}

#[derive(Debug, Clone, Serialize)]
pub struct Detection {
    pub gave_up: bool,
    /// `heuristic` | `classifier` | `heuristic (classifier unavailable)`.
    pub source: String,
    pub reason: String,
    pub heuristic: Heuristic,
    /// Whether the CLASSIFIER model was called.
    pub classifier_called: bool,
}

/// Decide whether `text` gives up. `force_classifier` = ask the classifier even if the
/// heuristics say No (low-confidence `finish`).
pub async fn detect(
    classifier: &Arc<dyn LlmProvider>,
    task: &str,
    text: &str,
    force_classifier: bool,
) -> Detection {
    let h = heuristic(text);
    if h == Heuristic::Yes {
        return Detection {
            gave_up: true,
            source: "heuristic".into(),
            reason: "inconclusive phrasing (e.g. \"could not find\")".into(),
            heuristic: h,
            classifier_called: false,
        };
    }
    if h == Heuristic::No && !force_classifier {
        return Detection {
            gave_up: false,
            source: "heuristic".into(),
            reason: String::new(),
            heuristic: h,
            classifier_called: false,
        };
    }
    let req = ChatRequest::new(vec![
        Message::system(
            "You check whether a research agent gave up. It gave up if its message is inconclusive: \
             it says it could not find the answer, hedges instead of answering, answers only part of \
             the task without saying what is missing, or stops before using its tools on obvious leads. \
             A concrete, supported answer is NOT giving up. Reply as JSON {\"gave_up\": bool, \"reason\": string}.",
        ),
        Message::user(format!(
            "Task: {task}\n\nAgent message:\n{}",
            text.chars().take(3000).collect::<String>()
        )),
    ])
    .with_json_schema(json!({"type": "object", "properties": {"gave_up": {"type": "boolean"},
        "reason": {"type": "string"}}, "required": ["gave_up", "reason"]}));
    match classifier.chat(req).await {
        Ok(resp) => match resp.json() {
            Ok(v) => Detection {
                gave_up: v["gave_up"].as_bool().unwrap_or(false),
                source: "classifier".into(),
                reason: v["reason"].as_str().unwrap_or_default().to_string(),
                heuristic: h,
                classifier_called: true,
            },
            Err(e) => fallback(h, format!("classifier output unreadable: {e}")),
        },
        Err(e) => fallback(h, format!("classifier unavailable: {e}")),
    }
}

/// Without a classifier answer an unsure message is not treated as a give-up (never block
/// progress on a missing key or a rate limit).
fn fallback(h: Heuristic, why: String) -> Detection {
    tracing::warn!(%why, "give-up classifier skipped");
    Detection {
        gave_up: false,
        source: "heuristic (classifier unavailable)".into(),
        reason: why,
        heuristic: h,
        classifier_called: true,
    }
}
