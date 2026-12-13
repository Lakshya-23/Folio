//! Strategy selector (SPEC §10.6): which context strategy an agent run uses, chosen per model
//! with UCB1 over `Strategy {name, model, runs, successes, mean_reward}` nodes. Every choice is a
//! `Decision` node with the scores and the reason, linked `BASED_ON` the strategy nodes.
//! No LLM calls.

use folio_graph::{Exec, Graph, Label, Rel};
use serde::Serialize;
use serde_json::{Value as Json, json};

/// How the agent manages its context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Strategy {
    /// One sub-agent per subgoal, each with a fresh compiled context; the orchestrator sees
    /// their result summaries.
    Isolate,
    /// A single agent with the compiled working set.
    Compile,
    /// A single agent with the compiled working set plus a rolling summary of older turns.
    CompileSummary,
}

impl Strategy {
    pub const ALL: [Strategy; 3] = [
        Strategy::Isolate,
        Strategy::Compile,
        Strategy::CompileSummary,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Strategy::Isolate => "isolate",
            Strategy::Compile => "compile",
            Strategy::CompileSummary => "compile_summary",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|x| x.as_str() == s.trim().to_ascii_lowercase())
    }
}

/// `auto` (UCB1) or a manual choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrategyChoice {
    Auto,
    Fixed(Strategy),
}

impl StrategyChoice {
    pub fn parse(s: &str) -> Option<Self> {
        if s.trim().eq_ignore_ascii_case("auto") || s.trim().is_empty() {
            Some(Self::Auto)
        } else {
            Strategy::parse(s).map(Self::Fixed)
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct StrategyStat {
    pub name: String,
    pub model: String,
    pub runs: i64,
    pub successes: i64,
    pub mean_reward: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Selection {
    pub strategy: Strategy,
    /// Per strategy: stats and its UCB score (`null` = never tried, tried first).
    pub scores: Vec<Json>,
    pub reason: String,
    pub decision_id: String,
}

fn sid(model: &str, name: &str) -> String {
    let clean: String = model
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("strat_{clean}_{name}")
}

/// Stats of every strategy for `model` (zeros for never-run strategies).
pub fn stats(graph: &Graph, model: &str) -> folio_graph::Result<Vec<StrategyStat>> {
    let rows = graph.query_sync(
        "MATCH (s:Strategy {model: $m}) RETURN s.name AS name, s.runs AS runs, s.successes AS ok, \
         s.mean_reward AS mean",
        json!({"m": model}),
    )?;
    Ok(Strategy::ALL
        .iter()
        .map(|st| {
            let r = rows
                .iter()
                .find(|r| r["name"].as_str() == Some(st.as_str()));
            StrategyStat {
                name: st.as_str().into(),
                model: model.into(),
                runs: r.and_then(|r| r["runs"].as_i64()).unwrap_or(0),
                successes: r.and_then(|r| r["ok"].as_i64()).unwrap_or(0),
                mean_reward: r.and_then(|r| r["mean"].as_f64()).unwrap_or(0.0),
            }
        })
        .collect())
}

/// Stats for every model that has any.
pub fn all_stats(graph: &Graph) -> folio_graph::Result<Vec<StrategyStat>> {
    let rows = graph.query_sync(
        "MATCH (s:Strategy) RETURN s.name AS name, s.model AS model, s.runs AS runs, s.successes AS ok, \
         s.mean_reward AS mean ORDER BY model, name",
        json!({}),
    )?;
    Ok(rows
        .iter()
        .map(|r| StrategyStat {
            name: r["name"].as_str().unwrap_or_default().into(),
            model: r["model"].as_str().unwrap_or_default().into(),
            runs: r["runs"].as_i64().unwrap_or(0),
            successes: r["ok"].as_i64().unwrap_or(0),
            mean_reward: r["mean"].as_f64().unwrap_or(0.0),
        })
        .collect())
}

/// Pick a strategy for `model` and record the decision in `session`.
pub fn select(
    graph: &Graph,
    session: &str,
    model: &str,
    choice: StrategyChoice,
    c: f64,
) -> folio_graph::Result<Selection> {
    let span = tracing::info_span!(
        "folio.strategy.select",
        session,
        model,
        strategy = tracing::field::Empty
    );
    let _g = span.enter();
    let st = stats(graph, model)?;
    let total: i64 = st.iter().map(|s| s.runs).sum();
    let ucb = |s: &StrategyStat| -> Option<f64> {
        (s.runs > 0)
            .then(|| s.mean_reward + c * ((total.max(1) as f64).ln() / s.runs as f64).sqrt())
    };
    let scores: Vec<Json> = st
        .iter()
        .map(|s| {
            json!({"name": s.name, "runs": s.runs, "successes": s.successes,
                   "mean_reward": s.mean_reward, "ucb": ucb(s)})
        })
        .collect();
    let (strategy, reason) = match choice {
        StrategyChoice::Fixed(x) => (x, format!("manual choice: {}", x.as_str())),
        StrategyChoice::Auto => {
            if let Some(untried) = st.iter().find(|s| s.runs == 0) {
                (
                    Strategy::parse(&untried.name).unwrap_or(Strategy::Compile),
                    format!(
                        "UCB1: '{}' has never run with {model}, so it is tried first",
                        untried.name
                    ),
                )
            } else {
                let best = st
                    .iter()
                    .max_by(|a, b| ucb(a).unwrap_or(0.0).total_cmp(&ucb(b).unwrap_or(0.0)))
                    .expect("three strategies");
                (
                    Strategy::parse(&best.name).unwrap_or(Strategy::Compile),
                    format!(
                        "UCB1: '{}' has the highest score {:.3} (mean reward {:.3} over {} runs, \
                         exploration c = {c:.2}, {total} runs in total)",
                        best.name,
                        ucb(best).unwrap_or(0.0),
                        best.mean_reward,
                        best.runs
                    ),
                )
            }
        }
    };
    span.record("strategy", strategy.as_str());
    let scores_json = serde_json::to_string(&scores).unwrap_or_default();
    let decision_id = graph.write_sync(|tx| {
        for s in Strategy::ALL {
            tx.run(
                "MERGE (x:Strategy {id: $id}) ON CREATE SET x.name = $n, x.model = $m, x.runs = 0, \
                 x.successes = 0, x.mean_reward = 0.0, x.created_at = $t",
                json!({"id": sid(model, s.as_str()), "n": s.as_str(), "m": model,
                       "t": folio_core::now_rfc3339()}),
            )?;
        }
        let d = tx.create(
            Label::Decision,
            json!({"session": session, "kind": "strategy", "text": reason, "choice": strategy.as_str(),
                   "model": model, "scores_json": scores_json, "manual": matches!(choice, StrategyChoice::Fixed(_))}),
        )?;
        for s in Strategy::ALL {
            tx.link(
                (Label::Decision, &d),
                Rel::BasedOn,
                (Label::Strategy, &sid(model, s.as_str())),
                json!({"chosen": s == strategy}),
            )?;
        }
        Ok::<_, folio_graph::GraphError>(d)
    })?;
    Ok(Selection {
        strategy,
        scores,
        reason,
        decision_id,
    })
}

/// Reward of one run: verified (1/0) minus a small penalty for tokens.
pub fn reward(
    verified: bool,
    tokens: u64,
    budget_tokens: usize,
    turns: usize,
    penalty: f64,
) -> f64 {
    let denom = (budget_tokens.max(1) * turns.max(1)) as f64;
    let used = (tokens as f64 / denom).min(1.0);
    (if verified { 1.0 } else { 0.0 }) - penalty * used
}

/// Fold one run's reward into the strategy's stats.
pub fn record(
    graph: &Graph,
    model: &str,
    strategy: Strategy,
    verified: bool,
    reward: f64,
) -> folio_graph::Result<()> {
    graph.query_sync(
        "MERGE (x:Strategy {id: $id}) ON CREATE SET x.name = $n, x.model = $m, x.runs = 0, x.successes = 0, \
         x.mean_reward = 0.0, x.created_at = $t \
         SET x.mean_reward = (x.mean_reward * x.runs + $r) / (x.runs + 1), x.runs = x.runs + 1, \
         x.successes = x.successes + $ok, x.updated_at = $t",
        json!({"id": sid(model, strategy.as_str()), "n": strategy.as_str(), "m": model, "r": reward,
               "ok": if verified { 1 } else { 0 }, "t": folio_core::now_rfc3339()}),
    )?;
    Ok(())
}
