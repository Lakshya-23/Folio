//! LlmProvider trait, genai adapter, mock + replay providers, and the per-role registry.

pub mod genai_provider;
pub mod mock;
pub mod provider;
pub mod ratelimit;
pub mod replay;
pub mod types;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use folio_core::{Config, ReplayMode, Role};

pub use genai_provider::{GenaiProvider, ModelSpec, PROVIDERS};
pub use mock::MockProvider;
pub use provider::{LlmError, LlmProvider, Result};
pub use replay::{ReplayProvider, ReplayStats, Unavailable};
pub use types::*;

/// One provider per role, each wrapped in the replay cache.
#[derive(Clone)]
pub struct Llm {
    roles: HashMap<Role, Arc<dyn LlmProvider>>,
    pub replay_stats: Arc<ReplayStats>,
}

impl Llm {
    /// Build from config. `replay_override` forces a mode and a single read/write dir (used by `folio demo`).
    pub fn from_config(
        cfg: &Config,
        replay_override: Option<(ReplayMode, PathBuf)>,
    ) -> Result<Self> {
        let stats = Arc::new(ReplayStats::default());
        let (mode, read_dirs, write_dir) = match replay_override {
            Some((m, dir)) => (m, vec![dir.clone()], dir),
            None => (
                cfg.replay.mode,
                vec![cfg.replay.dir.clone(), cfg.replay.demo_dir.clone()],
                cfg.replay.dir.clone(),
            ),
        };
        let mut roles = HashMap::new();
        for role in Role::ALL {
            let model = cfg.models.get(role).trim();
            // An unset role is not an error until something calls it.
            let (id, inner): (
                String,
                std::result::Result<Arc<dyn LlmProvider>, Unavailable>,
            ) = if model.is_empty() {
                (
                    format!("unset/{}", role.as_str()),
                    Err(Unavailable::NotConfigured(role.as_str().into())),
                )
            } else {
                let spec = ModelSpec::parse(model)?;
                let id = spec.id();
                let inner = match GenaiProvider::new(spec, &cfg.llm.rate_limit) {
                    Ok(p) => Ok(Arc::new(p) as Arc<dyn LlmProvider>),
                    Err(LlmError::MissingKey { env_var, .. }) => {
                        Err(Unavailable::MissingKey(env_var))
                    }
                    Err(e) => return Err(e),
                };
                (id, inner)
            };
            roles.insert(
                role,
                Arc::new(ReplayProvider::new(
                    inner,
                    id,
                    mode,
                    read_dirs.clone(),
                    write_dir.clone(),
                    stats.clone(),
                )) as Arc<dyn LlmProvider>,
            );
        }
        Ok(Self {
            roles,
            replay_stats: stats,
        })
    }

    /// Every role served by the same provider (tests: pass a `MockProvider`).
    pub fn single(p: Arc<dyn LlmProvider>) -> Self {
        Self {
            roles: Role::ALL.iter().map(|r| (*r, p.clone())).collect(),
            replay_stats: Arc::new(ReplayStats::default()),
        }
    }

    pub fn role(&self, role: Role) -> Arc<dyn LlmProvider> {
        // Every role is inserted at construction.
        self.roles[&role].clone()
    }
}

/// Model names the provider reports (e.g. `gemini`). Needs the provider key.
pub async fn list_models(provider: &str) -> Result<Vec<String>> {
    let kind = genai::adapter::AdapterKind::from_lower_str(provider)
        .ok_or_else(|| LlmError::BadModelSpec(format!("{provider}/?")))?;
    let key_env = ModelSpec::parse(&format!("{provider}/x"))?.key_env();
    if let Some(k) = key_env
        && !folio_core::keys::present(k)
    {
        return Err(LlmError::MissingKey {
            model: format!("{provider}/*"),
            env_var: k.into(),
        });
    }
    let client = genai_provider::keyed_client(key_env).map_err(|e| LlmError::Provider {
        model: provider.into(),
        message: e.to_string(),
    })?;
    client
        .all_model_names(kind, genai::resolver::ProviderConfig::default())
        .await
        .map_err(|e| LlmError::Provider {
            model: provider.into(),
            message: e.to_string(),
        })
}
