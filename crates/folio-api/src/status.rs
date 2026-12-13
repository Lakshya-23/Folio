//! `GET /v1/status`: what `folio doctor` checks, as JSON for the website. Key values are never
//! returned: only whether each variable is set and where from.

use std::path::Path;

use folio_core::{Config, ReplayMode, Role};
use folio_graph::Graph;
use folio_llm::ModelSpec;
use serde_json::{Value as Json, json};

pub fn count_json(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(|e| e.ok())
                .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                .count()
        })
        .unwrap_or(0)
}

fn dir_nonempty(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut it| it.next().is_some())
}

/// Per role: model, provider, key variable and whether it is set.
pub fn models(cfg: &Config) -> Vec<Json> {
    Role::ALL
        .iter()
        .map(|r| {
            let spec_s = cfg.models.get(*r);
            if spec_s.trim().is_empty() {
                return json!({"role": r.as_str(), "model": null, "error": "not set: choose a model in Settings"});
            }
            match ModelSpec::parse(spec_s) {
                Ok(spec) => json!({
                    "role": r.as_str(), "model": spec.id(), "provider": spec.provider,
                    "key_env": spec.key_env(), "key_present": spec.key_present(),
                }),
                Err(e) => json!({"role": r.as_str(), "model": spec_s, "error": e.to_string()}),
            }
        })
        .collect()
}

/// Every known provider: its key variable, whether it is set (and where), and which roles use it.
pub fn keys(cfg: &Config) -> Vec<Json> {
    folio_llm::PROVIDERS
        .iter()
        .map(|(id, name, env)| {
            let roles: Vec<&str> = Role::ALL
                .iter()
                .filter(|r| {
                    ModelSpec::parse(cfg.models.get(**r)).is_ok_and(|s| s.provider == *id)
                })
                .map(|r| r.as_str())
                .collect();
            json!({
                "provider": id, "name": name, "env_var": env,
                "present": folio_core::keys::present(env),
                "source": folio_core::keys::source(env),
                "used_by": roles,
            })
        })
        .chain(std::iter::once(json!({
            "provider": "langsmith", "name": "LangSmith (tracing, optional)", "env_var": "LANGSMITH_API_KEY",
            "present": folio_core::keys::present("LANGSMITH_API_KEY"),
            "source": folio_core::keys::source("LANGSMITH_API_KEY"), "used_by": [],
        })))
        .collect()
}

/// Node and relationship counts of the open store.
pub fn store(g: &Graph, cfg: &Config) -> Json {
    let labels = g
        .query_sync(
            "MATCH (n) RETURN labels(n)[0] AS label, count(*) AS n ORDER BY n DESC",
            json!({}),
        )
        .unwrap_or_default();
    let rels = g
        .query_sync("MATCH ()-[r]->() RETURN count(r) AS n", json!({}))
        .ok()
        .and_then(|r| r.first().and_then(|x| x["n"].as_i64()))
        .unwrap_or(0);
    let nodes: i64 = labels.iter().filter_map(|r| r["n"].as_i64()).sum();
    let size = std::fs::metadata(&cfg.storage.db)
        .map(|m| m.len())
        .unwrap_or(0);
    json!({
        "path": cfg.storage.db, "seed": cfg.storage.seed, "seed_exists": cfg.storage.seed.exists(),
        "nodes": nodes, "relationships": rels, "by_label": labels, "bytes": size,
        "migrations": g.migrations().unwrap_or_default(),
    })
}

/// The full status document.
pub fn status(g: &Graph, cfg: &Config, obs: &folio_obs::ObsStatus, restart: &[String]) -> Json {
    let models = models(cfg);
    let unset: Vec<String> = models
        .iter()
        .filter(|m| m["model"].is_null())
        .filter_map(|m| m["role"].as_str().map(String::from))
        .collect();
    let missing: Vec<String> = models
        .iter()
        .filter(|m| m["key_present"] == json!(false))
        .filter_map(|m| m["key_env"].as_str().map(String::from))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let local = count_json(&cfg.replay.dir);
    let demo = count_json(&cfg.replay.demo_dir);
    let live_ready = missing.is_empty() || cfg.replay.mode == ReplayMode::Replay;
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "cwd": std::env::current_dir().ok(),
        "http_addr": cfg.http.addr,
        "env_file": folio_core::keys::env_path(),
        "env_file_exists": folio_core::keys::env_path().exists(),
        "live_ready": live_ready,
        "missing_keys": missing,
        "unset_roles": unset,
        "keys": keys(cfg),
        "models": models,
        "replay": {
            "mode": cfg.replay.mode,
            "local": {"dir": cfg.replay.dir, "entries": local},
            "demo": {"dir": cfg.replay.demo_dir, "entries": demo},
        },
        "store": store(g, cfg),
        "embeddings": {
            "model": cfg.embeddings.model, "dims": cfg.embeddings.dims,
            "cache_dir": cfg.embeddings.cache_dir,
            "downloaded": cfg.embeddings.model.starts_with("hash") || dir_nonempty(&cfg.embeddings.cache_dir),
        },
        "tracing": {
            "trace_file": obs.trace_file, "langsmith": obs.langsmith, "warning": obs.warning,
            "langsmith_key_present": folio_core::keys::present("LANGSMITH_API_KEY"),
            "project": cfg.obs.langsmith_project,
            "capture_content": cfg.obs.capture_content,
        },
        "rate": folio_llm::ratelimit::snapshot(),
        "rate_limit": cfg.llm.rate_limit,
        "restart_required": restart,
    })
}
