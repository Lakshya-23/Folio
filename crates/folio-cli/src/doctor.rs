//! `folio doctor` (SPEC §8.4). Never prints key values.

use std::path::Path;

use folio_core::{Config, ReplayMode, Role};
use folio_llm::ModelSpec;
use folio_obs::ObsStatus;

fn count_json(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(|e| e.ok())
                .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                .count()
        })
        .unwrap_or(0)
}

fn dir_nonempty(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut it| it.next().is_some())
}

/// Returns the process exit code.
pub fn run(cfg: &Config, obs: &ObsStatus) -> i32 {
    let mut ok = true;
    println!("folio doctor\n");

    println!("Models (replay mode: {:?})", cfg.replay.mode);
    for role in Role::ALL {
        let spec_s = cfg.models.get(role);
        match ModelSpec::parse(spec_s) {
            Ok(spec) => {
                let key = match spec.key_env() {
                    None => "no key needed".to_string(),
                    Some(k) if spec.key_present() => format!("{k} set"),
                    Some(k) => {
                        if cfg.replay.mode != ReplayMode::Replay {
                            ok = false;
                        }
                        format!("{k} MISSING")
                    }
                };
                println!("  {:<13} {:<40} {}", role.as_str(), spec.id(), key);
            }
            Err(e) => {
                ok = false;
                println!("  {:<13} {e}", role.as_str());
            }
        }
    }

    println!("\nReplay cache");
    let local = count_json(&cfg.replay.dir);
    let demo = count_json(&cfg.replay.demo_dir);
    println!("  local {:<28} {local} entries", cfg.replay.dir.display());
    println!(
        "  demo  {:<28} {demo} entries",
        cfg.replay.demo_dir.display()
    );
    if cfg.replay.mode == ReplayMode::Replay && local + demo == 0 {
        ok = false;
        println!("  replay mode with an empty cache: nothing can run");
    }

    println!("\nStore");
    match folio_graph::store_stats(&cfg.storage.db) {
        Ok((n, r)) => println!(
            "  {}  {n} nodes, {r} relationships",
            cfg.storage.db.display()
        ),
        Err(e) => println!("  {}  {e}", cfg.storage.db.display()),
    }

    println!("\nEmbeddings");
    println!(
        "  {}  cache {} ({})",
        cfg.embeddings.model,
        cfg.embeddings.cache_dir.display(),
        if dir_nonempty(&cfg.embeddings.cache_dir) {
            "downloaded"
        } else {
            "not downloaded yet; first use fetches it from Hugging Face, no key needed"
        }
    );

    println!("\nTracing");
    match &obs.trace_file {
        Some(f) => println!("  trace file  {f}"),
        None => println!("  trace file  disabled"),
    }
    match &obs.langsmith {
        Some(l) => println!("  LangSmith   {l} (LANGSMITH_API_KEY set)"),
        None => println!("  LangSmith   off (set LANGSMITH_API_KEY to enable)"),
    }
    if let Some(w) = &obs.warning {
        println!("  warning     {w}");
    }

    println!(
        "\n{}",
        if ok {
            "OK"
        } else {
            "NOT READY for live runs (see above)"
        }
    );
    if ok { 0 } else { 1 }
}
