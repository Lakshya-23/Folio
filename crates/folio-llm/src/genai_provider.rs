//! `LlmProvider` backed by the `genai` crate, with per-model rate limiting and 429/5xx backoff.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use folio_core::config::RateLimit;
use genai::Client;
use genai::ModelIden;
use genai::chat::{
    ChatMessage, ChatOptions, ChatRequest as GReq, JsonSpec, Tool, ToolCall as GToolCall,
    ToolResponse,
};
use genai::resolver::AuthData;
use tracing::Instrument;

use crate::provider::{LlmError, LlmProvider, Result};
use crate::ratelimit::{Limiter, limiter_for, publish};
use crate::types::{ChatRequest, ChatResponse, MsgRole, ToolCall, Usage};

/// The supported providers: `(id, display name, env var holding the key)`. Models are not listed
/// anywhere in code: each role's `provider/model` comes from configuration (`folio.toml`, Settings).
pub const PROVIDERS: &[(&str, &str, &str)] = &[
    ("gemini", "Google Gemini", "GEMINI_API_KEY"),
    ("openai", "OpenAI", "OPENAI_API_KEY"),
    ("anthropic", "Anthropic", "ANTHROPIC_API_KEY"),
];

/// Parsed "provider/model".
#[derive(Debug, Clone)]
pub struct ModelSpec {
    pub provider: String,
    pub model: String,
}

impl ModelSpec {
    pub fn parse(s: &str) -> Result<Self> {
        let (p, m) = s
            .split_once('/')
            .ok_or_else(|| LlmError::BadModelSpec(s.into()))?;
        if p.is_empty() || m.is_empty() {
            return Err(LlmError::BadModelSpec(s.into()));
        }
        let provider = p.trim().to_ascii_lowercase();
        if !PROVIDERS.iter().any(|(id, _, _)| *id == provider) {
            return Err(LlmError::UnsupportedProvider(provider));
        }
        Ok(Self {
            provider,
            model: m.trim().into(),
        })
    }

    pub fn id(&self) -> String {
        format!("{}/{}", self.provider, self.model)
    }

    /// Env var holding the key for this provider.
    pub fn key_env(&self) -> Option<&'static str> {
        PROVIDERS
            .iter()
            .find(|(id, _, _)| *id == self.provider)
            .map(|(_, _, env)| *env)
    }

    pub fn key_present(&self) -> bool {
        self.key_env().is_some_and(folio_core::keys::present)
    }
}

pub struct GenaiProvider {
    spec: ModelSpec,
    id: String,
    client: Client,
    /// Model string handed to genai (namespaced).
    genai_model: String,
    limiter: Arc<Limiter>,
    rl: RateLimit,
}

impl GenaiProvider {
    /// Fails with `MissingKey` when the provider's key env var is not set.
    pub fn new(spec: ModelSpec, rl: &RateLimit) -> Result<Self> {
        if !spec.key_present() {
            return Err(LlmError::MissingKey {
                model: spec.id(),
                env_var: spec.key_env().unwrap_or_default().into(),
            });
        }
        let id = spec.id();
        let client = keyed_client(spec.key_env()).map_err(|e| client_err(&id, e))?;
        let genai_model = format!("{}::{}", spec.provider, spec.model);
        let limiter = limiter_for(&id, rl);
        Ok(Self {
            spec,
            id,
            client,
            genai_model,
            limiter,
            rl: rl.clone(),
        })
    }

    fn to_genai(req: &ChatRequest) -> Result<(GReq, ChatOptions)> {
        let mut g = GReq::default();
        for m in &req.messages {
            let msg: ChatMessage = match m.role {
                MsgRole::System => {
                    g = g.with_system(m.content.clone());
                    continue;
                }
                MsgRole::User => ChatMessage::user(m.content.clone()),
                MsgRole::Assistant => {
                    if let Some(raw) = &m.provider_raw {
                        serde_json::from_value::<ChatMessage>(raw.clone())?
                    } else if !m.tool_calls.is_empty() {
                        let calls: Vec<GToolCall> = m
                            .tool_calls
                            .iter()
                            .map(|c| GToolCall {
                                call_id: c.id.clone(),
                                fn_name: c.name.clone(),
                                fn_arguments: c.arguments.clone(),
                                thought_signatures: c.thought_signatures.clone(),
                            })
                            .collect();
                        ChatMessage::from(calls)
                    } else {
                        ChatMessage::assistant(m.content.clone())
                    }
                }
                MsgRole::Tool => ToolResponse::new(
                    m.tool_call_id.clone().unwrap_or_default(),
                    m.content.clone(),
                )
                .into(),
            };
            g = g.append_message(msg);
        }
        if !req.tools.is_empty() {
            g = g.with_tools(
                req.tools
                    .iter()
                    .map(|t| {
                        Tool::new(t.name.clone())
                            .with_description(t.description.clone())
                            .with_schema(t.parameters.clone())
                    })
                    .collect::<Vec<_>>(),
            );
        }
        let mut opts = ChatOptions::default();
        if let Some(t) = req.temperature {
            opts = opts.with_temperature(t);
        }
        if let Some(n) = req.max_tokens {
            opts = opts.with_max_tokens(n);
        }
        if let Some(schema) = &req.json_schema {
            opts = opts.with_response_format(JsonSpec::new("folio_output", schema.clone()));
        }
        Ok((g, opts))
    }

    fn convert_response(&self, res: genai::chat::ChatResponse) -> ChatResponse {
        let usage = Usage {
            input_tokens: res.usage.prompt_tokens.unwrap_or(0).max(0) as u64,
            output_tokens: res.usage.completion_tokens.unwrap_or(0).max(0) as u64,
        };
        let text = res.texts().join("");
        let tool_calls: Vec<ToolCall> = res
            .tool_calls()
            .into_iter()
            .map(|c| ToolCall {
                id: c.call_id.clone(),
                name: c.fn_name.clone(),
                arguments: c.fn_arguments.clone(),
                thought_signatures: c.thought_signatures.clone(),
            })
            .collect();
        let provider_raw = res
            .into_assistant_message_for_tool_use()
            .and_then(|m| serde_json::to_value(m).ok());
        ChatResponse {
            text,
            tool_calls,
            usage,
            model: self.id.clone(),
            provider_raw,
            cached: false,
        }
    }
}

/// A genai client whose API key is looked up in Folio's key store on every call, so
/// "Reload .env" takes effect without rebuilding anything.
pub(crate) fn keyed_client(key_env: Option<&'static str>) -> genai::Result<Client> {
    let Some(env) = key_env else {
        return Client::new();
    };
    Client::builder()
        .with_auth_resolver_fn(move |_iden: ModelIden| {
            Ok(Some(AuthData::from_single(
                folio_core::keys::get(env).unwrap_or_default(),
            )))
        })
        .build()
}

fn client_err(model: &str, e: genai::Error) -> LlmError {
    LlmError::Provider {
        model: model.into(),
        message: format!("building client: {e}"),
    }
}

fn retryable(err: &genai::Error) -> bool {
    match err.status() {
        Some(s) => s.as_u16() == 429 || s.is_server_error(),
        None => matches!(err, genai::Error::WebModelCall { .. }),
    }
}

#[async_trait]
impl LlmProvider for GenaiProvider {
    async fn chat(&self, req: ChatRequest) -> Result<ChatResponse> {
        let (greq, opts) = Self::to_genai(&req)?;
        let span = tracing::info_span!(
            "chat",
            gen_ai.operation.name = "chat",
            gen_ai.provider.name = %self.spec.provider,
            gen_ai.request.model = %self.spec.model,
            gen_ai.usage.input_tokens = tracing::field::Empty,
            gen_ai.usage.output_tokens = tracing::field::Empty,
            folio.retries = tracing::field::Empty,
        );
        async {
            let mut backoff = Duration::from_millis(self.rl.backoff_initial_ms);
            let mut attempt = 0u32;
            loop {
                self.limiter.acquire(&self.id).await?;
                match self
                    .client
                    .exec_chat(&self.genai_model, greq.clone(), Some(&opts))
                    .await
                {
                    Ok(res) => {
                        if attempt > 0 {
                            publish(&self.id, "ok", Duration::ZERO, attempt, None, None);
                        }
                        let out = self.convert_response(res);
                        let span = tracing::Span::current();
                        span.record("gen_ai.usage.input_tokens", out.usage.input_tokens);
                        span.record("gen_ai.usage.output_tokens", out.usage.output_tokens);
                        span.record("folio.retries", attempt);
                        return Ok(out);
                    }
                    Err(e) if retryable(&e) && attempt < self.rl.max_retries => {
                        attempt += 1;
                        publish(
                            &self.id,
                            "backoff",
                            backoff,
                            attempt,
                            e.status().map(|s| s.as_u16()),
                            None,
                        );
                        tracing::warn!(
                            model = %self.id,
                            attempt,
                            status = ?e.status().map(|s| s.as_u16()),
                            wait_ms = backoff.as_millis() as u64,
                            "llm call failed, backing off"
                        );
                        tokio::time::sleep(backoff).await;
                        backoff = (backoff * 2).min(Duration::from_millis(self.rl.backoff_max_ms));
                    }
                    Err(e) => {
                        let status = e.status().map(|s| s.as_u16());
                        let message = if retryable(&e) {
                            format!(
                                "still failing after {attempt} retries (HTTP {}). On the Gemini free tier this \
                                 usually means the per-minute or daily quota is used up; wait and try again. \
                                 Last error: {e}",
                                status.map(|s| s.to_string()).unwrap_or_else(|| "network".into())
                            )
                        } else {
                            e.to_string()
                        };
                        publish(&self.id, "failed", Duration::ZERO, attempt, status, Some(message.clone()));
                        return Err(LlmError::Provider {
                            model: self.id.clone(),
                            message,
                        });
                    }
                }
            }
        }
        .instrument(span)
        .await
    }

    fn model_id(&self) -> &str {
        &self.id
    }
}
