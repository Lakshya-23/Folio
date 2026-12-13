use async_trait::async_trait;

use crate::types::{ChatRequest, ChatResponse};

#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    #[error(
        "no API key for {model}: set {env_var} in .env, then press \"Reload .env\" on the Status page (the demo runs without a key)"
    )]
    MissingKey { model: String, env_var: String },
    #[error(
        "replay cache miss for {model} (key {key}): this call was never recorded; add a provider key to make it live"
    )]
    ReplayMiss { model: String, key: String },
    #[error("invalid model spec '{0}': expected 'provider/model'")]
    BadModelSpec(String),
    #[error("provider '{0}' is not supported: use gemini, openai or anthropic")]
    UnsupportedProvider(String),
    #[error("no model is set for the {role} role: choose one in Settings")]
    NotConfigured { role: String },
    #[error("daily request limit reached for {0}")]
    DailyLimit(String),
    #[error("provider error ({model}): {message}")]
    Provider { model: String, message: String },
    #[error("replay cache io: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization: {0}")]
    Json(#[from] serde_json::Error),
    #[error("mock provider exhausted")]
    MockExhausted,
}

pub type Result<T> = std::result::Result<T, LlmError>;

/// Every LLM call in Folio goes through this trait.
#[async_trait]
pub trait LlmProvider: Send + Sync {
    async fn chat(&self, req: ChatRequest) -> Result<ChatResponse>;
    /// "provider/model"
    fn model_id(&self) -> &str;
}
