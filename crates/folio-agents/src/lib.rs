//! Agents: extractor, memory mode, the agent loop (orchestrator, sub-agents, give-up detector,
//! verifier), the strategy selector, and the bundled demo.

pub mod agent;
pub mod corpus;
pub mod demo;
pub mod extract;
pub mod giveup;
pub mod memory;
pub mod strategy;

pub use agent::{Agent, EventSink, RunOpts, RunResult, describe_event};
pub use memory::{Answer, AskOpts, Bus, EventIn, Evidence, IngestOpts, IngestReport, Memory};
pub use strategy::{Strategy, StrategyChoice};

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error(transparent)]
    Llm(#[from] folio_llm::LlmError),
    #[error(transparent)]
    Graph(#[from] folio_graph::GraphError),
    #[error(transparent)]
    Derive(#[from] folio_derive::DeriveError),
    #[error("bad model output: {0}")]
    BadOutput(String),
}

pub type Result<T> = std::result::Result<T, AgentError>;
