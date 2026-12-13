//! `Graph`: a shared handle on one Relate store, with JSON-in/JSON-out queries, retried
//! write transactions, and migrations. Relate's API is synchronous; the async helpers run
//! work on the blocking pool.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use relate::{Connection, Database, Error as RelateError};
use serde_json::{Map, Value as Json, json};

use crate::value::{from_relate, params};
use crate::{GraphError, Result};

/// One result row, keyed by column name.
pub type Row = Map<String, Json>;

const MAX_CONFLICT_RETRIES: usize = 50;

/// Ordered schema migrations; `{{DIMS}}` is replaced with the embedding dimension.
const MIGRATIONS: &[(i64, &str)] = &[
    (1, include_str!("../migrations/001_init.cypher")),
    (2, include_str!("../migrations/002_agents.cypher")),
];

#[derive(Clone)]
pub struct Graph {
    db: Arc<Database>,
    path: PathBuf,
}

impl std::fmt::Debug for Graph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Graph").field("path", &self.path).finish()
    }
}

/// A write transaction handed to [`Graph::write`] closures.
pub struct Tx<'a> {
    conn: &'a mut Connection,
}

impl Tx<'_> {
    pub fn run(&mut self, cypher: &str, p: Json) -> Result<Vec<Row>> {
        run_on(self.conn, cypher, &p)
    }
}

fn run_on(conn: &mut Connection, cypher: &str, p: &Json) -> Result<Vec<Row>> {
    let r = conn.query_with_params(cypher, params(p))?;
    let cols = &r.header.columns;
    Ok(r.rows
        .iter()
        .map(|row| {
            cols.iter()
                .zip(row)
                .map(|(c, v)| (c.clone(), from_relate(v)))
                .collect()
        })
        .collect())
}

impl Graph {
    /// Open (or create) a store and apply pending migrations. `":memory:"` is allowed.
    pub fn open(path: &Path, dims: usize) -> Result<Self> {
        let s = path.to_string_lossy().to_string();
        if s != ":memory:"
            && let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| GraphError::Io(e.to_string()))?;
        }
        let db = Database::open(&s)?;
        let g = Graph {
            db: Arc::new(db),
            path: path.to_path_buf(),
        };
        g.migrate(dims)?;
        Ok(g)
    }

    /// Open an existing store read-only (no migrations); works beside other readers.
    pub fn open_read_only(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Err(GraphError::Missing(path.display().to_string()));
        }
        let db = Database::open_with(
            &path.to_string_lossy(),
            relate::OpenOptions::with_mode(relate::OpenMode::ReadOnly),
        )?;
        Ok(Graph {
            db: Arc::new(db),
            path: path.to_path_buf(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn database(&self) -> &Arc<Database> {
        &self.db
    }

    /// Run one autocommit statement (reads, or single-statement writes), retrying conflicts.
    pub fn query_sync(&self, cypher: &str, p: Json) -> Result<Vec<Row>> {
        let mut conn = self.db.connect()?;
        for _ in 0..MAX_CONFLICT_RETRIES {
            match run_on(&mut conn, cypher, &p) {
                Err(GraphError::Relate(RelateError::Conflict)) => std::thread::yield_now(),
                other => return other,
            }
        }
        Err(GraphError::Relate(RelateError::Conflict))
    }

    /// Run `f` inside one transaction; the whole closure is retried on write conflicts.
    /// Generic over the error type so callers can use their own (see [`TxError`]).
    pub fn write_sync<T, E: TxError>(
        &self,
        mut f: impl FnMut(&mut Tx) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        let mut conn = self.db.connect().map_err(|e| E::from(e.into()))?;
        for _ in 0..MAX_CONFLICT_RETRIES {
            conn.begin().map_err(|e| E::from(e.into()))?;
            let res = f(&mut Tx { conn: &mut conn });
            let res = res.and_then(|v| conn.commit().map(|_| v).map_err(|e| E::from(e.into())));
            match res {
                Ok(v) => return Ok(v),
                Err(e) if e.is_conflict() => {
                    let _ = conn.rollback();
                    std::thread::yield_now();
                }
                Err(e) => {
                    let _ = conn.rollback();
                    return Err(e);
                }
            }
        }
        Err(E::from(GraphError::Relate(RelateError::Conflict)))
    }

    pub async fn query(&self, cypher: impl Into<String>, p: Json) -> Result<Vec<Row>> {
        let g = self.clone();
        let cypher = cypher.into();
        blocking(move || g.query_sync(&cypher, p)).await
    }

    pub async fn write<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnMut(&mut Tx) -> Result<T> + Send + 'static,
    {
        let g = self.clone();
        blocking(move || g.write_sync(f)).await
    }

    /// Relate's plan-derived query type without running the statement: `"r"` (read only),
    /// `"w"`, `"rw"` or `"s"` (schema). Syntax errors come back as errors.
    pub fn query_type(&self, cypher: &str) -> Result<String> {
        let mut conn = self.db.connect()?;
        let env = relate::classify_wire(&mut conn, cypher, None);
        if let Some(e) = env.get("error").and_then(Json::as_str) {
            return Err(GraphError::Invalid(e.to_string()));
        }
        Ok(env
            .get("queryType")
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string())
    }

    pub fn checkpoint(&self) -> Result<()> {
        self.db.checkpoint()?;
        Ok(())
    }

    /// Applied migration versions, ascending.
    pub fn migrations(&self) -> Result<Vec<i64>> {
        let rows = self.query_sync(
            "MATCH (m:Migration) RETURN m.version AS v ORDER BY v",
            json!({}),
        )?;
        Ok(rows.iter().filter_map(|r| r["v"].as_i64()).collect())
    }

    fn migrate(&self, dims: usize) -> Result<()> {
        let applied = self.migrations()?;
        for (version, text) in MIGRATIONS {
            if applied.contains(version) {
                continue;
            }
            let text = text.replace("{{DIMS}}", &dims.to_string());
            for stmt in statements(&text) {
                self.query_sync(&stmt, json!({}))?;
            }
            self.query_sync(
                "CREATE (:Migration {version: $v, applied_at: $t, dims: $d})",
                json!({"v": version, "t": folio_core::now_rfc3339(), "d": dims}),
            )?;
            tracing::info!(version, "applied migration");
        }
        Ok(())
    }
}

/// Errors usable from [`Graph::write_sync`]: convertible from [`GraphError`] and able to say
/// whether they are a retryable write conflict.
pub trait TxError: From<GraphError> {
    fn is_conflict(&self) -> bool;
}

impl TxError for GraphError {
    fn is_conflict(&self) -> bool {
        matches!(self, GraphError::Relate(RelateError::Conflict))
    }
}

/// Split a migration file into statements (`;`-terminated, `//` comment lines dropped).
fn statements(text: &str) -> Vec<String> {
    let body: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    body.split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// Run sync graph work on the blocking pool.
pub async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| GraphError::Io(format!("blocking task: {e}")))?
}
