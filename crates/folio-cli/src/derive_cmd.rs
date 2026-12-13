//! `folio derive …` and `folio query`.

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use folio_core::Config;
use folio_derive::{Derive, FactOp, RuleSpec};
use folio_graph::Graph;
use serde_json::Value as Json;

#[derive(Subcommand)]
pub enum DeriveCmd {
    /// List derived values.
    List,
    /// Show the derivation tree of a key.
    Explain { key: String },
    /// Recompute from scratch in memory and compare with stored values.
    Verify,
    /// Recompute every rule group (e.g. refresh window rules).
    Recompute,
    /// Add or replace a rule: JSON spec, or @file.json.
    Rule {
        spec: String,
        /// The natural-language text the rule came from.
        #[arg(long)]
        source_text: Option<String>,
    },
    /// List rules.
    Rules,
    /// Apply fact ops: a JSON op or array of ops ({"op":"assert",...} / {"op":"retract",...}), or @file.
    Fact { ops: String },
}

fn read_arg(s: &str) -> Result<Json> {
    let text = match s.strip_prefix('@') {
        Some(path) => std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?,
        None => s.to_string(),
    };
    Ok(serde_json::from_str(&text)?)
}

fn print(v: &impl serde::Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}

pub fn open_engine(cfg: &Config, with_embeddings: bool) -> Result<Derive> {
    let g = Graph::open(&cfg.storage.db, cfg.embeddings.dims)?;
    let e = if with_embeddings {
        Some(folio_graph::embed::from_config(&cfg.embeddings)?)
    } else {
        None
    };
    Ok(Derive::new(g, e))
}

pub fn run(cfg: &Config, session: &str, cmd: DeriveCmd) -> Result<i32> {
    let writes = matches!(
        cmd,
        DeriveCmd::Rule { .. } | DeriveCmd::Fact { .. } | DeriveCmd::Recompute
    );
    let d = open_engine(cfg, writes)?;
    match cmd {
        DeriveCmd::List => print(&d.list(session)?)?,
        DeriveCmd::Rules => print(&d.rules(session)?)?,
        DeriveCmd::Explain { key } => match d.explain(session, &key)? {
            Some(t) => print(&t)?,
            None => bail!("no derived key '{key}' in session '{session}'"),
        },
        DeriveCmd::Verify => {
            let m = d.verify(session)?;
            if m.is_empty() {
                println!("ok: every derived value in '{session}' matches a from-scratch recompute");
            } else {
                print(&m)?;
                return Ok(1);
            }
        }
        DeriveCmd::Recompute => print(&d.recompute(session, |_| true)?)?,
        DeriveCmd::Rule { spec, source_text } => {
            let spec = RuleSpec::from_json(&read_arg(&spec)?).map_err(|e| anyhow::anyhow!(e))?;
            print(&d.add_rule(session, spec, source_text.as_deref(), None)?)?
        }
        DeriveCmd::Fact { ops } => {
            let v = read_arg(&ops)?;
            let ops: Vec<FactOp> = if v.is_array() {
                serde_json::from_value(v)?
            } else {
                vec![serde_json::from_value(v)?]
            };
            print(&d.apply(session, &ops)?)?
        }
    }
    d.graph().checkpoint()?;
    Ok(0)
}

/// Read-only Cypher passthrough.
pub fn query(cfg: &Config, cypher: &str, params: Option<&str>) -> Result<i32> {
    let g = Graph::open_read_only(&cfg.storage.db)?;
    let p = match params {
        Some(p) => read_arg(p)?,
        None => serde_json::json!({}),
    };
    for row in g.query_sync(cypher, p)? {
        println!("{}", serde_json::to_string(&row)?);
    }
    Ok(0)
}
