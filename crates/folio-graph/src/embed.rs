//! Text embeddings. `local/bge-small-en-v1.5` runs BGE-small (384 dims) via fastembed — no API
//! key; the model is downloaded once into `embeddings.cache_dir`. `hash` is a deterministic
//! feature-hashing embedder (no download) for tests and fully offline runs.

use std::sync::{Arc, Mutex};

use folio_core::config::Embeddings as EmbedConfig;

use crate::{GraphError, Result};

pub trait Embedder: Send + Sync {
    fn name(&self) -> &str;
    fn dims(&self) -> usize;
    /// Embed a batch; one L2-normalised vector per input.
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>>;

    fn embed_one(&self, text: &str) -> Result<Vec<f32>> {
        Ok(self.embed(&[text.to_string()])?.pop().unwrap_or_default())
    }
}

pub type SharedEmbedder = Arc<dyn Embedder>;

/// Build the embedder named by `embeddings.model` (env `FOLIO_EMBEDDINGS`).
pub fn from_config(cfg: &EmbedConfig) -> Result<SharedEmbedder> {
    match cfg.model.as_str() {
        "hash" => Ok(Arc::new(HashEmbedder::new(cfg.dims))),
        "local/bge-small-en-v1.5" | "bge-small-en-v1.5" => {
            if cfg.dims != 384 {
                return Err(GraphError::Invalid(format!(
                    "bge-small-en-v1.5 has 384 dims, config says {}",
                    cfg.dims
                )));
            }
            Ok(Arc::new(FastEmbedder::bge_small(&cfg.cache_dir)?))
        }
        other => Err(GraphError::Invalid(format!(
            "unknown embeddings model '{other}' (use local/bge-small-en-v1.5 or hash)"
        ))),
    }
}

/// Embed off the async runtime.
pub async fn embed_async(e: SharedEmbedder, texts: Vec<String>) -> Result<Vec<Vec<f32>>> {
    crate::store::blocking(move || e.embed(&texts)).await
}

pub struct FastEmbedder {
    model: Mutex<fastembed::TextEmbedding>,
}

impl FastEmbedder {
    pub fn bge_small(cache_dir: &std::path::Path) -> Result<Self> {
        let opts = fastembed::TextInitOptions::new(fastembed::EmbeddingModel::BGESmallENV15)
            .with_cache_dir(cache_dir.to_path_buf())
            .with_show_download_progress(false);
        let model = fastembed::TextEmbedding::try_new(opts)
            .map_err(|e| GraphError::Embed(e.to_string()))?;
        Ok(Self {
            model: Mutex::new(model),
        })
    }
}

impl Embedder for FastEmbedder {
    fn name(&self) -> &str {
        "local/bge-small-en-v1.5"
    }
    fn dims(&self) -> usize {
        384
    }
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(vec![]);
        }
        let mut m = self
            .model
            .lock()
            .map_err(|_| GraphError::Embed("embedder lock poisoned".into()))?;
        m.embed(texts, None)
            .map_err(|e| GraphError::Embed(e.to_string()))
    }
}

/// Deterministic bag of words + bigrams, signed feature hashing (FNV-1a), L2-normalised.
pub struct HashEmbedder {
    dims: usize,
}

impl HashEmbedder {
    pub fn new(dims: usize) -> Self {
        Self { dims: dims.max(8) }
    }
}

fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Lowercased alphanumeric tokens.
pub fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
        .collect()
}

impl Embedder for HashEmbedder {
    fn name(&self) -> &str {
        "hash"
    }
    fn dims(&self) -> usize {
        self.dims
    }
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        Ok(texts
            .iter()
            .map(|t| {
                let toks = tokens(t);
                let mut v = vec![0f32; self.dims];
                let mut add = |f: &str, w: f32| {
                    let h = fnv1a(f);
                    let i = (h % self.dims as u64) as usize;
                    v[i] += if (h >> 63) == 0 { w } else { -w };
                };
                for tk in &toks {
                    add(tk, 1.0);
                }
                for w in toks.windows(2) {
                    add(&format!("{} {}", w[0], w[1]), 0.5);
                }
                let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                if n > 0.0 {
                    v.iter_mut().for_each(|x| *x /= n);
                }
                v
            })
            .collect())
    }
}
