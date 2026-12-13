//! Replay cache (SPEC §8.3): key = sha256(model_id + canonical JSON of the request).
//! Files: `<dir>/<key>.json` holding `{model, request, response}`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;
use folio_core::ReplayMode;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::provider::{LlmError, LlmProvider, Result};
use crate::types::{ChatRequest, ChatResponse};

/// Sort object keys recursively so the key does not depend on map insertion order.
fn canonical(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<_> = m.keys().collect();
            keys.sort();
            let mut out = Map::new();
            for k in keys {
                out.insert(k.clone(), canonical(&m[k]));
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(canonical).collect()),
        other => other.clone(),
    }
}

pub fn cache_key(model_id: &str, req: &ChatRequest) -> Result<String> {
    // Provider-native blobs (thought signatures) vary between runs; key on the semantic request only.
    let mut req = req.clone();
    for m in &mut req.messages {
        m.provider_raw = None;
        for c in &mut m.tool_calls {
            c.thought_signatures = None;
        }
    }
    let body = serde_json::to_string(&canonical(&serde_json::to_value(&req)?))?;
    let mut h = Sha256::new();
    h.update(model_id.as_bytes());
    h.update(b"\n");
    h.update(body.as_bytes());
    Ok(hex::encode(h.finalize()))
}

#[derive(Default, Debug)]
pub struct ReplayStats {
    pub hits: AtomicU64,
    pub misses: AtomicU64,
}

/// Why a role has no live provider (calls can still be served from the replay cache).
#[derive(Debug, Clone)]
pub enum Unavailable {
    /// The provider's key env var is not set.
    MissingKey(String),
    /// No model is configured for this role.
    NotConfigured(String),
}

pub struct ReplayProvider {
    inner: std::result::Result<Arc<dyn LlmProvider>, Unavailable>,
    model_id: String,
    mode: ReplayMode,
    read_dirs: Vec<PathBuf>,
    write_dir: PathBuf,
    pub stats: Arc<ReplayStats>,
}

impl ReplayProvider {
    /// `inner` is `Err` when the live provider cannot be built (no key, or no model set).
    pub fn new(
        inner: std::result::Result<Arc<dyn LlmProvider>, Unavailable>,
        model_id: String,
        mode: ReplayMode,
        read_dirs: Vec<PathBuf>,
        write_dir: PathBuf,
        stats: Arc<ReplayStats>,
    ) -> Self {
        Self {
            inner,
            model_id,
            mode,
            read_dirs,
            write_dir,
            stats,
        }
    }

    fn lookup(&self, key: &str) -> Option<ChatResponse> {
        for d in &self.read_dirs {
            let p = d.join(format!("{key}.json"));
            if let Ok(text) = std::fs::read_to_string(&p)
                && let Ok(v) = serde_json::from_str::<Value>(&text)
                && let Some(r) = v.get("response")
                && let Ok(mut resp) = serde_json::from_value::<ChatResponse>(r.clone())
            {
                resp.cached = true;
                return Some(resp);
            }
        }
        None
    }

    fn store(&self, key: &str, req: &ChatRequest, resp: &ChatResponse) -> Result<()> {
        std::fs::create_dir_all(&self.write_dir)?;
        let v = serde_json::json!({ "model": self.model_id, "request": req, "response": resp });
        write_atomic(
            &self.write_dir.join(format!("{key}.json")),
            &serde_json::to_vec_pretty(&v)?,
        )?;
        Ok(())
    }

    async fn live(&self, key: &str, req: ChatRequest) -> Result<ChatResponse> {
        match &self.inner {
            Ok(p) => {
                let resp = p.chat(req.clone()).await?;
                if self.mode != ReplayMode::Off {
                    self.store(key, &req, &resp)?;
                }
                Ok(resp)
            }
            Err(Unavailable::MissingKey(env_var)) => Err(LlmError::MissingKey {
                model: self.model_id.clone(),
                env_var: env_var.clone(),
            }),
            Err(Unavailable::NotConfigured(role)) => {
                Err(LlmError::NotConfigured { role: role.clone() })
            }
        }
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(tmp, path)
}

#[async_trait]
impl LlmProvider for ReplayProvider {
    async fn chat(&self, req: ChatRequest) -> Result<ChatResponse> {
        if self.mode == ReplayMode::Off {
            return self.live("", req).await;
        }
        let key = cache_key(&self.model_id, &req)?;
        if self.mode != ReplayMode::Record
            && let Some(hit) = self.lookup(&key)
        {
            self.stats.hits.fetch_add(1, Ordering::Relaxed);
            tracing::debug!(model = %self.model_id, key = %key, "replay hit");
            return Ok(hit);
        }
        self.stats.misses.fetch_add(1, Ordering::Relaxed);
        if self.mode == ReplayMode::Replay {
            return Err(LlmError::ReplayMiss {
                model: self.model_id.clone(),
                key,
            });
        }
        self.live(&key, req).await
    }

    fn model_id(&self) -> &str {
        &self.model_id
    }
}
