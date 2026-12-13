//! Relate wrapper, schema migrations, typed queries, embeddings, hybrid search.

use std::path::Path;

pub mod embed;
pub mod nodes;
pub mod schema;
pub mod search;
pub mod store;
pub mod value;

pub use embed::{Embedder, SharedEmbedder};
pub use nodes::Exec;
pub use relate;
pub use schema::{Label, Rel};
pub use search::{Hit, SearchOpts, hybrid_search};
pub use store::{Graph, Row, Tx, TxError};

#[derive(Debug, thiserror::Error)]
pub enum GraphError {
    #[error("relate: {0}")]
    Relate(#[from] relate::Error),
    #[error("store not found: {0}")]
    Missing(String),
    #[error("invalid: {0}")]
    Invalid(String),
    #[error("embeddings: {0}")]
    Embed(String),
    #[error("io: {0}")]
    Io(String),
}

pub type Result<T> = std::result::Result<T, GraphError>;

/// Node and relationship counts of a store, opened read-only.
pub fn store_stats(path: &Path) -> Result<(i64, i64)> {
    if !path.exists() {
        return Err(GraphError::Missing(path.display().to_string()));
    }
    let db = relate::Database::open_with(
        &path.to_string_lossy(),
        relate::OpenOptions::with_mode(relate::OpenMode::ReadOnly),
    )?;
    let mut c = db.connect()?;
    let n = c.query("MATCH (n) RETURN count(n)")?;
    let r = c.query("MATCH ()-[r]->() RETURN count(r)")?;
    let get = |q: &relate::QueryResult| match q.rows.first().and_then(|r| r.first()) {
        Some(relate::Value::Int(i)) => *i,
        _ => 0,
    };
    Ok((get(&n), get(&r)))
}
