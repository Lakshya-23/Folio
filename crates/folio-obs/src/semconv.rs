//! Span and attribute names in one place. OTel GenAI semantic conventions are still changing,
//! so every name Folio emits lives here.

// --- OTel GenAI semconv (operation names / span names)
pub const OP_CHAT: &str = "chat";
pub const OP_INVOKE_AGENT: &str = "invoke_agent";
pub const OP_EXECUTE_TOOL: &str = "execute_tool";
pub const EVENT_CONVERSATION_COMPACTED: &str = "gen_ai.conversation.compacted";

// --- OTel GenAI semconv attributes
pub const GEN_AI_OPERATION_NAME: &str = "gen_ai.operation.name";
pub const GEN_AI_PROVIDER_NAME: &str = "gen_ai.provider.name";
pub const GEN_AI_REQUEST_MODEL: &str = "gen_ai.request.model";
pub const GEN_AI_USAGE_INPUT_TOKENS: &str = "gen_ai.usage.input_tokens";
pub const GEN_AI_USAGE_OUTPUT_TOKENS: &str = "gen_ai.usage.output_tokens";
pub const GEN_AI_AGENT_NAME: &str = "gen_ai.agent.name";
pub const GEN_AI_TOOL_NAME: &str = "gen_ai.tool.name";

// --- Folio custom spans (SPEC §11)
pub const SPAN_LLM_CALL: &str = "folio.llm.call";
pub const SPAN_CONTEXT_COMPILE: &str = "folio.context.compile";
pub const SPAN_FOLD_OFFLOAD: &str = "folio.fold.offload";
pub const SPAN_RECALL: &str = "folio.recall";
pub const SPAN_RECALL_PROACTIVE: &str = "folio.recall.proactive";
pub const SPAN_DERIVE_RECOMPUTE: &str = "folio.derive.recompute";
pub const SPAN_GIVEUP_DETECTED: &str = "folio.giveup.detected";
pub const SPAN_VERIFY: &str = "folio.verify";
pub const SPAN_EXTRACT: &str = "folio.extract";
