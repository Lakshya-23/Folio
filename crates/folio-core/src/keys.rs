//! Secrets and env-style settings, reloadable at runtime without touching the process
//! environment (`set_var` is unsound in a multi-threaded process).
//!
//! Lookup order: the `.env` file (as last loaded) wins, then the real process environment as it
//! was at startup. Values are never logged; callers ask for presence with [`present`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

struct Store {
    /// Process environment captured at startup (before any `.env` was read).
    process: HashMap<String, String>,
    /// Parsed `.env` file.
    file: HashMap<String, String>,
    path: Option<PathBuf>,
}

fn store() -> &'static RwLock<Store> {
    static S: OnceLock<RwLock<Store>> = OnceLock::new();
    S.get_or_init(|| {
        RwLock::new(Store {
            process: std::env::vars().collect(),
            file: HashMap::new(),
            path: None,
        })
    })
}

/// Capture the process environment and load `path` (usually `.env`). Call once at startup,
/// before anything reads keys. A missing file is fine.
pub fn init(path: impl AsRef<Path>) {
    let _ = store();
    reload_from(path.as_ref());
}

/// Re-read the `.env` file given to [`init`]. Returns the number of entries read.
pub fn reload() -> usize {
    let path = store()
        .read()
        .ok()
        .and_then(|s| s.path.clone())
        .unwrap_or_else(|| PathBuf::from(".env"));
    reload_from(&path)
}

fn reload_from(path: &Path) -> usize {
    let mut file = HashMap::new();
    if let Ok(iter) = dotenvy::from_path_iter(path) {
        for (k, v) in iter.flatten() {
            file.insert(k, v);
        }
    }
    let n = file.len();
    if let Ok(mut s) = store().write() {
        s.file = file;
        s.path = Some(path.to_path_buf());
    }
    n
}

/// The value of `name` (non-empty), `.env` first, then the startup environment.
pub fn get(name: &str) -> Option<String> {
    let s = store().read().ok()?;
    s.file
        .get(name)
        .or_else(|| s.process.get(name))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Whether `name` has a non-empty value.
pub fn present(name: &str) -> bool {
    get(name).is_some()
}

/// Where the value of `name` comes from: `".env"`, `"environment"`, or `None` when unset.
pub fn source(name: &str) -> Option<&'static str> {
    let s = store().read().ok()?;
    let nonempty = |v: &String| !v.trim().is_empty();
    if s.file.get(name).is_some_and(nonempty) {
        Some(".env")
    } else if s.process.get(name).is_some_and(nonempty) {
        Some("environment")
    } else {
        None
    }
}

/// The `.env` path in use.
pub fn env_path() -> PathBuf {
    store()
        .read()
        .ok()
        .and_then(|s| s.path.clone())
        .unwrap_or_else(|| PathBuf::from(".env"))
}
