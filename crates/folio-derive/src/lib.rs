//! Derive engine: rule DSL, rule → Cypher compiler, incremental recompute over `DERIVED_FROM`,
//! explanations, and a from-scratch `verify`.

pub mod compile;
pub mod engine;
pub mod expr;
pub mod spec;

pub use engine::{Derive, FactOp, Mismatch, NewFact, Report, Retraction};
pub use spec::{Kind, RuleSpec};

#[derive(Debug, thiserror::Error)]
pub enum DeriveError {
    #[error(transparent)]
    Graph(#[from] folio_graph::GraphError),
    #[error("invalid rule: {0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, DeriveError>;

impl folio_graph::TxError for DeriveError {
    fn is_conflict(&self) -> bool {
        matches!(self, DeriveError::Graph(g) if g.is_conflict())
    }
}
