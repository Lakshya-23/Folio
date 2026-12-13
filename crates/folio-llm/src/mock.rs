//! Scripted provider for deterministic tests (no network, no keys).

use std::collections::VecDeque;
use std::sync::Mutex;

use async_trait::async_trait;

use crate::provider::{LlmError, LlmProvider, Result};
use crate::types::{ChatRequest, ChatResponse, Usage};

pub struct MockProvider {
    id: String,
    script: Mutex<VecDeque<ChatResponse>>,
    /// Requests received, for assertions.
    pub seen: Mutex<Vec<ChatRequest>>,
}

impl MockProvider {
    pub fn new(responses: Vec<ChatResponse>) -> Self {
        Self {
            id: "mock/mock".into(),
            script: Mutex::new(responses.into()),
            seen: Mutex::new(Vec::new()),
        }
    }

    /// Convenience: a script of plain-text replies.
    pub fn texts(replies: &[&str]) -> Self {
        Self::new(
            replies
                .iter()
                .map(|t| ChatResponse {
                    text: (*t).into(),
                    tool_calls: vec![],
                    usage: Usage::default(),
                    model: "mock/mock".into(),
                    provider_raw: None,
                    cached: false,
                })
                .collect(),
        )
    }
}

#[async_trait]
impl LlmProvider for MockProvider {
    async fn chat(&self, req: ChatRequest) -> Result<ChatResponse> {
        self.seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(req);
        self.script
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
            .ok_or(LlmError::MockExhausted)
    }

    fn model_id(&self) -> &str {
        &self.id
    }
}
