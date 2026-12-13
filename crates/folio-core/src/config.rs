//! Configuration: built-in defaults < `folio.toml` < environment. CLI flags are applied by the binary on top.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("reading {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("parsing {path}: {source}")]
    Parse {
        path: PathBuf,
        source: toml::de::Error,
    },
    #[error("invalid value for {key}: {value}")]
    Invalid { key: String, value: String },
}

/// Model roles (SPEC §8.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Orchestrator,
    Extractor,
    Subagent,
    Answer,
    Classifier,
    Judge,
}

impl Role {
    pub const ALL: [Role; 6] = [
        Role::Orchestrator,
        Role::Extractor,
        Role::Subagent,
        Role::Answer,
        Role::Classifier,
        Role::Judge,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Role::Orchestrator => "orchestrator",
            Role::Extractor => "extractor",
            Role::Subagent => "subagent",
            Role::Answer => "answer",
            Role::Classifier => "classifier",
            Role::Judge => "judge",
        }
    }

    pub fn env_key(self) -> String {
        format!("FOLIO_MODEL_{}", self.as_str().to_uppercase())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReplayMode {
    Auto,
    Record,
    Replay,
    Off,
}

impl std::str::FromStr for ReplayMode {
    type Err = ConfigError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "record" => Ok(Self::Record),
            "replay" => Ok(Self::Replay),
            "off" => Ok(Self::Off),
            _ => Err(ConfigError::Invalid {
                key: "FOLIO_REPLAY".into(),
                value: s.into(),
            }),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Storage {
    /// Working store (gitignored). Seeded from `seed` on first start when missing.
    pub db: PathBuf,
    /// Committed store built by `folio demo --record`; copied to `db` when `db` is missing.
    pub seed: PathBuf,
    pub state_dir: PathBuf,
}
impl Default for Storage {
    fn default() -> Self {
        Self {
            db: ".folio/folio.rl".into(),
            seed: "data/folio.rl".into(),
            state_dir: ".folio".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Models {
    pub orchestrator: String,
    pub extractor: String,
    pub subagent: String,
    pub answer: String,
    pub classifier: String,
    pub judge: String,
}
/// No built-in models: every role's `provider/model` comes from `folio.toml` (or Settings, or
/// `FOLIO_MODEL_<ROLE>`). An unset role fails with "choose a model in Settings" when it is used.
impl Default for Models {
    fn default() -> Self {
        Self {
            orchestrator: String::new(),
            extractor: String::new(),
            subagent: String::new(),
            answer: String::new(),
            classifier: String::new(),
            judge: String::new(),
        }
    }
}
impl Models {
    pub fn get(&self, role: Role) -> &str {
        match role {
            Role::Orchestrator => &self.orchestrator,
            Role::Extractor => &self.extractor,
            Role::Subagent => &self.subagent,
            Role::Answer => &self.answer,
            Role::Classifier => &self.classifier,
            Role::Judge => &self.judge,
        }
    }
    fn get_mut(&mut self, role: Role) -> &mut String {
        match role {
            Role::Orchestrator => &mut self.orchestrator,
            Role::Extractor => &mut self.extractor,
            Role::Subagent => &mut self.subagent,
            Role::Answer => &mut self.answer,
            Role::Classifier => &mut self.classifier,
            Role::Judge => &mut self.judge,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RateLimit {
    pub requests_per_minute: u32,
    /// Requests per minute for specific models ("provider/model"), where the provider's limit
    /// differs from `requests_per_minute`.
    pub per_model: BTreeMap<String, u32>,
    pub requests_per_day: u32,
    pub max_retries: u32,
    pub backoff_initial_ms: u64,
    pub backoff_max_ms: u64,
}
impl Default for RateLimit {
    fn default() -> Self {
        Self {
            requests_per_minute: 8,
            per_model: BTreeMap::new(),
            requests_per_day: 0,
            max_retries: 6,
            backoff_initial_ms: 2000,
            backoff_max_ms: 60_000,
        }
    }
}

impl RateLimit {
    /// Requests per minute for `model_id` ("provider/model").
    pub fn rpm_for(&self, model_id: &str) -> u32 {
        self.per_model
            .get(model_id)
            .copied()
            .unwrap_or(self.requests_per_minute)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Llm {
    pub rate_limit: RateLimit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Replay {
    pub mode: ReplayMode,
    pub dir: PathBuf,
    pub demo_dir: PathBuf,
}
impl Default for Replay {
    fn default() -> Self {
        Self {
            mode: ReplayMode::Auto,
            dir: ".folio/replay".into(),
            demo_dir: "demo/replay".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Embeddings {
    pub model: String,
    pub dims: usize,
    pub cache_dir: PathBuf,
}
impl Default for Embeddings {
    fn default() -> Self {
        Self {
            model: "local/bge-small-en-v1.5".into(),
            dims: 384,
            cache_dir: ".folio/models".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Weights {
    pub rel: f64,
    pub graph: f64,
    pub recency: f64,
    #[serde(rename = "type")]
    pub type_: f64,
}
impl Default for Weights {
    fn default() -> Self {
        Self {
            rel: 0.45,
            graph: 0.25,
            recency: 0.15,
            type_: 0.15,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Context {
    pub budget_tokens: usize,
    pub recent_turns: usize,
    pub subgoal_hops: usize,
    pub cap_pinned: f64,
    pub cap_neighbourhood: f64,
    pub cap_derived: f64,
    pub cap_frontier: f64,
    pub cap_recalled: f64,
    pub cap_recent: f64,
    pub weights: Weights,
    /// Ablation: `false` = memory answers use raw top-k hits instead of the compiled,
    /// derived-first context.
    pub compiler: bool,
}
impl Default for Context {
    fn default() -> Self {
        Self {
            budget_tokens: 6000,
            recent_turns: 4,
            subgoal_hops: 2,
            cap_pinned: 0.10,
            cap_neighbourhood: 0.20,
            cap_derived: 0.20,
            cap_frontier: 0.10,
            cap_recalled: 0.20,
            cap_recent: 0.20,
            weights: Weights::default(),
            compiler: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Fold {
    pub max_inline_tokens: usize,
}
impl Default for Fold {
    fn default() -> Self {
        Self {
            max_inline_tokens: 800,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Recall {
    pub k: usize,
    pub proactive_k: usize,
    pub rrf_k: f64,
    /// Ablation: `false` turns proactive recall off (agent hints and the entity expansion of
    /// memory answers).
    pub proactive: bool,
}
impl Default for Recall {
    fn default() -> Self {
        Self {
            k: 8,
            proactive_k: 3,
            rrf_k: 60.0,
            proactive: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchMemory {
    pub near_duplicate_threshold: f64,
}
impl Default for SearchMemory {
    fn default() -> Self {
        Self {
            near_duplicate_threshold: 0.92,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Extract {
    pub batch_size: usize,
}
impl Default for Extract {
    fn default() -> Self {
        Self { batch_size: 12 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Agents {
    /// Turn budget for a whole run (orchestrator + sub-agents).
    pub max_turns: usize,
    /// Turn budget of one sub-agent (`isolate` strategy).
    pub subagent_max_turns: usize,
    /// Sub-agents running at once. 1 = one at a time (free-tier friendly).
    pub max_concurrent_subagents: usize,
    /// Default strategy: `auto` (UCB1) | `isolate` | `compile` | `compile_summary`.
    pub strategy: String,
    /// UCB1 exploration constant.
    pub strategy_ucb_c: f64,
    /// Reward = verified (1/0) − penalty × tokens / (budget × turns).
    pub strategy_token_penalty: f64,
    /// `finish` with a confidence below this is checked by the give-up classifier.
    pub giveup_confidence_threshold: f64,
}
impl Default for Agents {
    fn default() -> Self {
        Self {
            max_turns: 40,
            subagent_max_turns: 12,
            max_concurrent_subagents: 1,
            strategy: "auto".into(),
            strategy_ucb_c: std::f64::consts::SQRT_2,
            strategy_token_penalty: 0.1,
            giveup_confidence_threshold: 0.6,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Obs {
    pub trace_file: PathBuf,
    pub capture_content: bool,
    pub langsmith_endpoint: String,
    pub langsmith_project: String,
}
impl Default for Obs {
    fn default() -> Self {
        Self {
            trace_file: "traces/folio-traces.jsonl".into(),
            capture_content: false,
            langsmith_endpoint: "https://api.smith.langchain.com/otel/v1/traces".into(),
            langsmith_project: "folio".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Http {
    pub addr: String,
}
impl Default for Http {
    fn default() -> Self {
        Self {
            addr: "127.0.0.1:8787".into(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub storage: Storage,
    pub models: Models,
    pub llm: Llm,
    pub replay: Replay,
    pub embeddings: Embeddings,
    pub context: Context,
    pub fold: Fold,
    pub recall: Recall,
    pub search_memory: SearchMemory,
    pub extract: Extract,
    pub agents: Agents,
    pub obs: Obs,
    pub http: Http,
}

impl Config {
    /// Load `folio.toml` (if present) from `path`, then apply environment overrides.
    /// The caller loads `.env` first (dotenvy) so `.env` values count as environment.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let mut cfg = if path.exists() {
            let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
                path: path.into(),
                source,
            })?;
            toml::from_str(&text).map_err(|source| ConfigError::Parse {
                path: path.into(),
                source,
            })?
        } else {
            Config::default()
        };
        cfg.apply_env(crate::keys::get)?;
        Ok(cfg)
    }

    /// Parse a `folio.toml` document (no environment overrides): validation for the settings API.
    pub fn from_toml_str(text: &str) -> Result<Self, ConfigError> {
        toml::from_str(text).map_err(|source| ConfigError::Parse {
            path: "folio.toml".into(),
            source,
        })
    }

    /// Environment variables that override `folio.toml` keys, with the dotted key they override.
    /// The settings page marks these fields as "set in .env".
    pub fn env_overrides() -> Vec<(String, String)> {
        let mut out = Vec::new();
        for role in Role::ALL {
            if crate::keys::present(&role.env_key()) {
                out.push((role.env_key(), format!("models.{}", role.as_str())));
            }
        }
        let pairs = [
            ("FOLIO_DB", "storage.db"),
            ("FOLIO_REPLAY", "replay.mode"),
            ("FOLIO_EMBEDDINGS", "embeddings.model"),
            ("FOLIO_TRACE_FILE", "obs.trace_file"),
            ("FOLIO_TRACE_CONTENT", "obs.capture_content"),
            ("LANGSMITH_OTEL_ENDPOINT", "obs.langsmith_endpoint"),
            ("LANGSMITH_PROJECT", "obs.langsmith_project"),
            ("FOLIO_HTTP_ADDR", "http.addr"),
            ("FOLIO_RPM", "llm.rate_limit.requests_per_minute"),
        ];
        for (env, key) in pairs {
            if crate::keys::present(env) {
                out.push((env.to_string(), key.to_string()));
            }
        }
        out
    }

    fn apply_env(&mut self, get: impl Fn(&str) -> Option<String>) -> Result<(), ConfigError> {
        let get = |k: &str| get(k).filter(|v| !v.trim().is_empty());
        for role in Role::ALL {
            if let Some(v) = get(&role.env_key()) {
                *self.models.get_mut(role) = v;
            }
        }
        if let Some(v) = get("FOLIO_DB") {
            self.storage.db = v.into();
        }
        if let Some(v) = get("FOLIO_REPLAY") {
            self.replay.mode = v.parse()?;
        }
        if let Some(v) = get("FOLIO_EMBEDDINGS") {
            self.embeddings.model = v;
        }
        if let Some(v) = get("FOLIO_TRACE_FILE") {
            self.obs.trace_file = v.into();
        }
        if let Some(v) = get("FOLIO_TRACE_CONTENT") {
            self.obs.capture_content = matches!(v.as_str(), "1" | "true" | "yes");
        }
        if let Some(v) = get("LANGSMITH_OTEL_ENDPOINT") {
            self.obs.langsmith_endpoint = v;
        }
        if let Some(v) = get("LANGSMITH_PROJECT") {
            self.obs.langsmith_project = v;
        }
        if let Some(v) = get("FOLIO_HTTP_ADDR") {
            self.http.addr = v;
        }
        if let Some(v) = get("FOLIO_RPM") {
            self.llm.rate_limit.requests_per_minute =
                v.parse().map_err(|_| ConfigError::Invalid {
                    key: "FOLIO_RPM".into(),
                    value: v.clone(),
                })?;
        }
        Ok(())
    }
}
