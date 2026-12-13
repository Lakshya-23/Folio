//! Folio's provider-neutral chat types. Serializable so the replay cache can key and store them.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MsgRole {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_signatures: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: MsgRole,
    #[serde(default)]
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    /// For `Tool` messages: the call this answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Provider-native assistant message (keeps reasoning / thought signatures for tool-use round trips).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_raw: Option<Value>,
}

impl Message {
    fn new(role: MsgRole, content: impl Into<String>) -> Self {
        Self {
            role,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            provider_raw: None,
        }
    }
    pub fn system(c: impl Into<String>) -> Self {
        Self::new(MsgRole::System, c)
    }
    pub fn user(c: impl Into<String>) -> Self {
        Self::new(MsgRole::User, c)
    }
    pub fn assistant(c: impl Into<String>) -> Self {
        Self::new(MsgRole::Assistant, c)
    }
    pub fn tool_result(call_id: impl Into<String>, content: impl Into<String>) -> Self {
        let mut m = Self::new(MsgRole::Tool, content);
        m.tool_call_id = Some(call_id.into());
        m
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON Schema of the arguments object.
    pub parameters: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatRequest {
    pub messages: Vec<Message>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolSpec>,
    /// Structured output: JSON Schema the reply must match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_schema: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
}

impl ChatRequest {
    pub fn new(messages: Vec<Message>) -> Self {
        Self {
            messages,
            temperature: Some(0.0),
            ..Default::default()
        }
    }
    pub fn with_tools(mut self, tools: Vec<ToolSpec>) -> Self {
        self.tools = tools;
        self
    }
    pub fn with_json_schema(mut self, schema: Value) -> Self {
        self.json_schema = Some(schema);
        self
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatResponse {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default)]
    pub usage: Usage,
    /// "provider/model" that produced it.
    pub model: String,
    /// Provider-native assistant message for tool-use round trips.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_raw: Option<Value>,
    /// True when served from the replay cache (never stored).
    #[serde(skip)]
    pub cached: bool,
}

impl ChatResponse {
    /// The assistant message to append to the conversation before tool results.
    pub fn to_message(&self) -> Message {
        Message {
            role: MsgRole::Assistant,
            content: self.text.clone(),
            tool_calls: self.tool_calls.clone(),
            tool_call_id: None,
            provider_raw: self.provider_raw.clone(),
        }
    }

    /// Parse the text as JSON (tolerates ```json fences).
    pub fn json(&self) -> Result<Value, serde_json::Error> {
        let t = self.text.trim();
        let t = t
            .strip_prefix("```json")
            .or_else(|| t.strip_prefix("```"))
            .map(|s| s.trim_end().trim_end_matches("```"))
            .unwrap_or(t);
        serde_json::from_str(t.trim())
    }
}
