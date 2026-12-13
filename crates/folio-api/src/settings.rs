//! Settings: read and write `folio.toml` (comments kept), hot-swap what can change at runtime,
//! and reload `.env` without a restart.

use std::path::Path;

use folio_core::Config;
use serde_json::{Value as Json, json};
use toml_edit::{DocumentMut, Item, Table, Value};

/// Sections whose changes need a restart (the store, embedder, tracing and HTTP listener are
/// opened once at startup).
pub const RESTART_SECTIONS: &[&str] = &["storage", "embeddings", "obs", "http"];

/// Config as the settings page sees it.
pub fn view(path: &Path, effective: &Config, restart: &[String]) -> Json {
    let file: Option<Config> = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| Config::from_toml_str(&t).ok());
    let overrides: Vec<Json> = Config::env_overrides()
        .into_iter()
        .map(|(env, key)| json!({"env": env, "key": key}))
        .collect();
    json!({
        "path": path,
        "config": effective,
        "file": file,
        "defaults": Config::default(),
        "overrides": overrides,
        "restart_required": restart,
        "restart_sections": RESTART_SECTIONS,
        "providers": folio_llm::PROVIDERS
            .iter()
            .map(|(id, name, env)| json!({"id": id, "name": name, "env_var": env}))
            .collect::<Vec<_>>(),
    })
}

fn to_toml(v: &Json) -> Option<Value> {
    Some(match v {
        Json::Bool(b) => Value::from(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Value::from(i),
            None => Value::from(n.as_f64()?),
        },
        Json::String(s) => Value::from(s.as_str()),
        _ => return None,
    })
}

/// Write `new` into the table, keeping existing comments/formatting of unchanged keys and the
/// decoration of changed ones.
fn merge(table: &mut Table, new: &serde_json::Map<String, Json>) {
    for (k, v) in new {
        match v {
            Json::Object(o) => {
                if !table.contains_key(k) || !table[k].is_table() {
                    let mut t = Table::new();
                    t.set_implicit(false);
                    table.insert(k, Item::Table(t));
                }
                if let Some(t) = table[k].as_table_mut() {
                    merge(t, o);
                }
            }
            Json::Null | Json::Array(_) => {}
            leaf => {
                let Some(mut nv) = to_toml(leaf) else {
                    continue;
                };
                match table.get_mut(k).and_then(Item::as_value_mut) {
                    Some(old) => {
                        if old.to_string().trim() == nv.to_string().trim() {
                            continue;
                        }
                        *nv.decor_mut() = old.decor().clone();
                        *old = nv;
                    }
                    None => {
                        table.insert(k, Item::Value(nv));
                    }
                }
            }
        }
    }
}

/// Only the leaves of `new` that differ from `old` (numbers compared by value).
fn changed(old: &Json, new: &Json) -> Option<Json> {
    match (old, new) {
        (Json::Object(o), Json::Object(n)) => {
            let mut out = serde_json::Map::new();
            for (k, v) in n {
                let prev = o.get(k).unwrap_or(&Json::Null);
                if let Some(d) = changed(prev, v) {
                    out.insert(k.clone(), d);
                }
            }
            (!out.is_empty()).then_some(Json::Object(out))
        }
        (Json::Number(a), Json::Number(b)) if a.as_f64() == b.as_f64() => None,
        (a, b) if a == b => None,
        (_, b) => Some(b.clone()),
    }
}

/// Validate `body` (a full or partial config as JSON) and write the keys it changes to `path`,
/// keeping the file's comments and formatting. Returns the effective config (file +
/// environment overrides).
pub fn save(path: &Path, body: &Json) -> Result<Config, String> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let base: Config = if text.trim().is_empty() {
        Config::default()
    } else {
        Config::from_toml_str(&text).map_err(|e| e.to_string())?
    };
    let base_json = serde_json::to_value(&base).map_err(|e| e.to_string())?;
    let mut merged = base_json.clone();
    merge_json(&mut merged, body);
    let parsed: Config =
        serde_json::from_value(merged).map_err(|e| format!("invalid settings: {e}"))?;
    validate(&parsed)?;
    // Typed values from the validated struct; only what changed is written.
    let canon = serde_json::to_value(&parsed).map_err(|e| e.to_string())?;
    if let Some(Json::Object(diff)) = changed(&base_json, &canon) {
        let mut doc: DocumentMut = text.parse().map_err(|e| format!("folio.toml: {e}"))?;
        merge(doc.as_table_mut(), &diff);
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, doc.to_string()).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    }
    Config::load(path).map_err(|e| e.to_string())
}

/// Restart-required sections that differ between two configs.
pub fn restart_sections(old: &Config, new: &Config) -> Vec<String> {
    let old = serde_json::to_value(old).unwrap_or(Json::Null);
    let new = serde_json::to_value(new).unwrap_or(Json::Null);
    RESTART_SECTIONS
        .iter()
        .filter(|s| changed(&old[**s], &new[**s]).is_some())
        .map(|s| s.to_string())
        .collect()
}

fn merge_json(base: &mut Json, patch: &Json) {
    match (base, patch) {
        (Json::Object(b), Json::Object(p)) => {
            for (k, v) in p {
                match b.get_mut(k) {
                    Some(slot) if slot.is_object() && v.is_object() => merge_json(slot, v),
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, p) => *b = p.clone(),
    }
}

fn validate(c: &Config) -> Result<(), String> {
    for r in folio_core::Role::ALL {
        let m = c.models.get(r).trim();
        if !m.is_empty() {
            folio_llm::ModelSpec::parse(m).map_err(|e| format!("models.{}: {e}", r.as_str()))?;
        }
    }
    let ctx = &c.context;
    let caps = ctx.cap_pinned
        + ctx.cap_neighbourhood
        + ctx.cap_derived
        + ctx.cap_frontier
        + ctx.cap_recalled
        + ctx.cap_recent;
    if caps > 1.0 + 1e-9 {
        return Err(format!(
            "context caps add up to {caps:.2}; they are fractions of the budget and must total at most 1.0"
        ));
    }
    if ctx.budget_tokens < 500 {
        return Err("context.budget_tokens must be at least 500".into());
    }
    if c.llm.rate_limit.requests_per_minute == 0 {
        return Err("llm.rate_limit.requests_per_minute must be at least 1".into());
    }
    if let Some((m, _)) = c
        .llm
        .rate_limit
        .per_model
        .iter()
        .find(|(_, rpm)| **rpm == 0)
    {
        return Err(format!(
            "llm.rate_limit.per_model.\"{m}\" must be at least 1"
        ));
    }
    if c.agents.max_turns == 0 || c.agents.subagent_max_turns == 0 {
        return Err("agents.max_turns and agents.subagent_max_turns must be at least 1".into());
    }
    if folio_agents::StrategyChoice::parse(&c.agents.strategy).is_none() {
        return Err("agents.strategy must be auto, isolate, compile or compile_summary".into());
    }
    Ok(())
}
