//! The `folio` binary.

mod derive_cmd;
mod doctor;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use folio_core::{Config, ReplayMode, Role};

#[derive(Parser)]
#[command(
    name = "folio",
    version,
    about = "A context graph that keeps AI agents' memory organised, correct, and provable."
)]
struct Cli {
    /// Config file.
    #[arg(long, global = true, default_value = "folio.toml")]
    config: PathBuf,
    /// Relate store path (overrides FOLIO_DB).
    #[arg(long, global = true)]
    db: Option<PathBuf>,
    /// Replay mode: auto | record | replay | off (overrides FOLIO_REPLAY).
    #[arg(long, global = true)]
    replay: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Check config, keys, store, replay cache, tracing.
    Doctor,
    /// Send one prompt to a role's model (smoke test for keys, replay and tracing).
    Chat {
        prompt: String,
        #[arg(long, default_value = "answer")]
        role: String,
    },
    /// List models a provider offers (needs its key): gemini, openai or anthropic.
    Models { provider: String },
    /// Derive engine: rules, facts, derived values, explanations, verification.
    Derive {
        #[arg(long, short, default_value = "default")]
        session: String,
        #[command(subcommand)]
        cmd: derive_cmd::DeriveCmd,
    },
    /// Ingest events (memory mode): a JSONL file of {id?, text, occurred_at?, source?}.
    Ingest {
        session: String,
        file: PathBuf,
        /// Ablation: don't extract rules from text.
        #[arg(long)]
        no_rules: bool,
    },
    /// Answer a question from memory.
    Ask {
        session: String,
        question: String,
        /// Ablation: leave derived values out of the answer context.
        #[arg(long)]
        no_derive: bool,
        /// Evaluate "now" (window rules) at this RFC 3339 time.
        #[arg(long)]
        as_of: Option<String>,
        /// Print the full JSON (gathered nodes, derivation trees).
        #[arg(long)]
        json: bool,
    },
    /// Run the agent on a task (live, or from the replay cache).
    Run {
        task: String,
        #[arg(long)]
        session: Option<String>,
        /// Directory of .md/.txt documents to load as the searchable corpus.
        #[arg(long)]
        corpus: Option<PathBuf>,
        #[arg(long)]
        max_turns: Option<usize>,
        /// auto (UCB1) | isolate | compile | compile_summary
        #[arg(long)]
        strategy: Option<String>,
    },
    /// Continue an agent session from its last completed turn.
    Resume {
        session: String,
        #[arg(long)]
        max_turns: Option<usize>,
        #[arg(long)]
        strategy: Option<String>,
    },
    /// The bundled demo: replay it with no key, or record it (`--record`, needs a key) into
    /// `demo/replay/` and the committed store `data/folio.rl`. Recording is resumable.
    Demo {
        #[arg(long)]
        record: bool,
        /// Memory questions only (skip the long agent task).
        #[arg(long)]
        skip_agent: bool,
        #[arg(long, default_value = "demo")]
        dir: PathBuf,
    },
    /// Compile the context working set for a focus text and show what was packed (writes a ContextSnapshot).
    Context {
        session: String,
        focus: String,
        #[arg(long)]
        goal: Option<String>,
        #[arg(long)]
        subgoal: Option<String>,
        /// Print the full system message too.
        #[arg(long)]
        show: bool,
    },
    /// Run the agent's recall tool.
    Recall {
        session: String,
        query: String,
        #[arg(long, default_value_t = 8)]
        k: usize,
    },
    /// MCP server over stdio (`claude mcp add folio -- folio mcp`). `--http` = `folio serve` (MCP at /mcp).
    Mcp {
        #[arg(long)]
        http: bool,
    },
    /// Export a session as one JSON document for the replay viewer.
    Export {
        session: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// HTTP API + SSE + MCP at /mcp.
    Serve {
        #[arg(long)]
        addr: Option<String>,
    },
    /// Read-only Cypher against the store (the store must not be open for writing elsewhere).
    Query {
        cypher: String,
        /// JSON object of parameters, or @file.json.
        #[arg(long)]
        params: Option<String>,
    },
}

/// Progress lines on stderr for `folio run`.
fn print_event(kind: &str, p: serde_json::Value) {
    if let Some(line) = folio_agents::describe_event(kind, &p) {
        eprintln!("{line}");
    }
}

fn strategy_opt(s: Option<&str>, default: &str) -> Result<folio_agents::StrategyChoice> {
    folio_agents::StrategyChoice::parse(s.unwrap_or(default)).ok_or_else(|| {
        anyhow::anyhow!("strategy must be auto, isolate, compile or compile_summary")
    })
}

/// First start: copy the committed store to the working store.
fn seed_store(cfg: &Config) {
    let (db, seed) = (&cfg.storage.db, &cfg.storage.seed);
    if !db.exists() && seed.exists() && db != seed {
        if let Some(dir) = db.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match std::fs::copy(seed, db) {
            Ok(_) => eprintln!("seeded {} from {}", db.display(), seed.display()),
            Err(e) => eprintln!(
                "could not seed {} from {}: {e}",
                db.display(),
                seed.display()
            ),
        }
    }
}

fn parse_role(s: &str) -> Result<Role> {
    Role::ALL
        .into_iter()
        .find(|r| r.as_str() == s.to_ascii_lowercase())
        .ok_or_else(|| anyhow::anyhow!("unknown role '{s}'"))
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let serving = matches!(cli.cmd, Cmd::Serve { .. } | Cmd::Mcp { http: true });
    if serving
        && !std::path::Path::new(".env").exists()
        && std::path::Path::new(".env.example").exists()
    {
        match std::fs::copy(".env.example", ".env") {
            Ok(_) => eprintln!("created .env from .env.example: put your API key there"),
            Err(e) => eprintln!("could not create .env: {e}"),
        }
    }
    folio_core::keys::init(".env");
    let mut cfg = Config::load(&cli.config)?;
    let db_override = cli.db.clone();
    if let Some(db) = cli.db {
        cfg.storage.db = db;
    }
    let replay_override = match &cli.replay {
        Some(r) => Some(r.parse::<ReplayMode>()?),
        None => None,
    };
    if let Some(r) = replay_override {
        cfg.replay.mode = r;
    }
    let recording = matches!(cli.cmd, Cmd::Demo { record: true, .. });
    if recording {
        // The recording builds the committed store itself.
        cfg.storage.db = cfg.storage.seed.clone();
    } else if db_override.is_none() {
        seed_store(&cfg);
    }
    let obs = folio_obs::init(&cfg, "folio");

    let code = match cli.cmd {
        Cmd::Doctor => doctor::run(&cfg, &obs.status),
        Cmd::Chat { prompt, role } => {
            let role = parse_role(&role)?;
            let llm = folio_llm::Llm::from_config(&cfg, None)?;
            let p = llm.role(role);
            let span = tracing::info_span!(
                "invoke_agent",
                gen_ai.agent.name = "folio-chat",
                gen_ai.operation.name = "invoke_agent"
            );
            let _g = span.enter();
            let res = p
                .chat(folio_llm::ChatRequest::new(vec![folio_llm::Message::user(
                    prompt,
                )]))
                .await?;
            println!("{}", res.text);
            eprintln!(
                "[{} | in {} / out {} tokens | {}]",
                res.model,
                res.usage.input_tokens,
                res.usage.output_tokens,
                if res.cached { "replay cache" } else { "live" }
            );
            0
        }
        Cmd::Derive { session, cmd } => derive_cmd::run(&cfg, &session, cmd)?,
        Cmd::Ingest {
            session,
            file,
            no_rules,
        } => {
            let mem = folio_agents::Memory::from_config(std::sync::Arc::new(cfg.clone()))?;
            let text = std::fs::read_to_string(&file)?;
            let mut events = Vec::new();
            for (i, line) in text
                .lines()
                .enumerate()
                .filter(|(_, l)| !l.trim().is_empty())
            {
                events.push(
                    serde_json::from_str::<folio_agents::EventIn>(line)
                        .map_err(|e| anyhow::anyhow!("{}:{}: {e}", file.display(), i + 1))?,
                );
            }
            let rep = mem
                .ingest(
                    &session,
                    events,
                    &folio_agents::IngestOpts {
                        extract_rules: !no_rules,
                        defer: false,
                    },
                )
                .await?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
            0
        }
        Cmd::Ask {
            session,
            question,
            no_derive,
            as_of,
            json,
        } => {
            let mem = folio_agents::Memory::from_config(std::sync::Arc::new(cfg.clone()))?;
            let opts = folio_agents::AskOpts {
                use_derived: !no_derive,
                as_of,
                ..Default::default()
            };
            let ans = mem.ask(&session, &question, &opts).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&ans)?);
            } else {
                println!("{}", ans.answer);
                eprintln!(
                    "[{} items gathered | {} tokens | {} ms]",
                    ans.gathered.len(),
                    ans.tokens_used,
                    ans.latency_ms
                );
            }
            0
        }
        Cmd::Run {
            task,
            session,
            corpus,
            max_turns,
            strategy,
        } => {
            let mem = folio_agents::Memory::from_config(std::sync::Arc::new(cfg.clone()))?;
            let session = session.unwrap_or_else(|| folio_core::new_id("ses"));
            mem.ensure_session(&session).await?;
            if let Some(dir) = corpus {
                let n = folio_agents::corpus::load(&mem.graph, &mem.embedder, &session, &dir)?;
                eprintln!("loaded {n} documents into {session}");
            }
            let agent = folio_agents::Agent::new(&mem).with_sink(std::sync::Arc::new(print_event));
            let opts = folio_agents::RunOpts {
                max_turns: max_turns.unwrap_or(cfg.agents.max_turns),
                strategy: strategy_opt(strategy.as_deref(), &cfg.agents.strategy)?,
            };
            let res = agent.run(&session, &task, &opts).await?;
            println!("{}", serde_json::to_string_pretty(&res)?);
            if res.verified { 0 } else { 2 }
        }
        Cmd::Resume {
            session,
            max_turns,
            strategy,
        } => {
            let mem = folio_agents::Memory::from_config(std::sync::Arc::new(cfg.clone()))?;
            let agent = folio_agents::Agent::new(&mem).with_sink(std::sync::Arc::new(print_event));
            let opts = folio_agents::RunOpts {
                max_turns: max_turns.unwrap_or(cfg.agents.max_turns),
                strategy: strategy_opt(strategy.as_deref(), "auto")?,
            };
            let res = agent.resume(&session, &opts).await?;
            println!("{}", serde_json::to_string_pretty(&res)?);
            if res.verified { 0 } else { 2 }
        }
        Cmd::Context {
            session,
            focus,
            goal,
            subgoal,
            show,
        } => {
            let g = folio_graph::Graph::open(&cfg.storage.db, cfg.embeddings.dims)?;
            let e = folio_graph::embed::from_config(&cfg.embeddings)?;
            let c = folio_context::Compiler::new(g, e, cfg.context.clone());
            let out = c.compile(&folio_context::CompileInput {
                session,
                system: "You are a Folio agent.".into(),
                goal_id: goal,
                active_subgoal: subgoal,
                focus,
                ..Default::default()
            })?;
            if show {
                println!("{}\n---", out.messages[0].content);
            }
            println!("{}", serde_json::to_string_pretty(&out)?);
            0
        }
        Cmd::Recall { session, query, k } => {
            let g = folio_graph::Graph::open(&cfg.storage.db, cfg.embeddings.dims)?;
            let e = folio_graph::embed::from_config(&cfg.embeddings)?;
            let r = folio_context::Recall::new(g, e, cfg.recall.rrf_k);
            println!(
                "{}",
                serde_json::to_string_pretty(&r.recall(&session, &query, k, None)?)?
            );
            0
        }
        Cmd::Mcp { http } => {
            let mem = std::sync::Arc::new(folio_agents::Memory::from_config(std::sync::Arc::new(
                cfg.clone(),
            ))?);
            if http {
                let state = folio_api::AppState::new(mem)
                    .with_obs(obs.status.clone())
                    .with_config(
                        cli.config.clone(),
                        folio_api::Overrides {
                            db: db_override.clone(),
                            replay: replay_override,
                        },
                    );
                folio_api::serve(state, &cfg.http.addr).await?;
            } else {
                folio_mcp::serve_stdio(mem).await?;
            }
            0
        }
        Cmd::Export { session, out } => {
            let mem = folio_agents::Memory::from_config(std::sync::Arc::new(cfg.clone()))?;
            let doc = folio_api::export::export_session(&mem.graph, &mem.derive, &session)?;
            if let Some(dir) = out.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&out, serde_json::to_string(&doc)?)?;
            eprintln!(
                "exported {} nodes, {} edges, {} turns to {}",
                doc["graph"]["nodes"].as_array().map_or(0, |a| a.len()),
                doc["graph"]["edges"].as_array().map_or(0, |a| a.len()),
                doc["turns"].as_array().map_or(0, |a| a.len()),
                out.display()
            );
            0
        }
        Cmd::Serve { addr } => {
            let mem = folio_agents::Memory::from_config(std::sync::Arc::new(cfg.clone()))?;
            let addr = addr.unwrap_or_else(|| cfg.http.addr.clone());
            let state = folio_api::AppState::new(std::sync::Arc::new(mem))
                .with_obs(obs.status.clone())
                .with_config(
                    cli.config.clone(),
                    folio_api::Overrides {
                        db: db_override.clone(),
                        replay: replay_override,
                    },
                );
            folio_api::serve(state, &addr).await?;
            0
        }
        Cmd::Demo {
            record,
            skip_agent,
            dir,
        } => {
            let mem = folio_agents::Memory::from_config(std::sync::Arc::new(cfg.clone()))?;
            let progress = |stage: &str, data: serde_json::Value| {
                if let Some(m) = data["message"].as_str() {
                    eprintln!("[{stage}] {m}");
                } else if stage == "answer" {
                    eprintln!(
                        "  {} {} -> {}",
                        if data["correct"].as_bool() == Some(true) {
                            "ok "
                        } else {
                            "XX "
                        },
                        data["question"].as_str().unwrap_or(""),
                        data["answer"].as_str().unwrap_or("")
                    );
                }
            };
            let opts = folio_agents::demo::DemoOpts {
                dir,
                record,
                skip_agent,
            };
            let rep = folio_agents::demo::run_demo(&mem, &opts, &progress).await?;
            let doc = folio_api::export::export_session(&mem.graph, &mem.derive, &rep.session)?;
            std::fs::create_dir_all("public/sessions")?;
            std::fs::write(
                format!("public/sessions/{}.json", rep.session),
                serde_json::to_string(&doc)?,
            )?;
            eprintln!(
                "\n{}/{} memory answers correct | replay cache: {} hits, {} misses | store {}",
                rep.correct,
                rep.questions.len(),
                rep.replay_hits,
                rep.replay_misses,
                cfg.storage.db.display()
            );
            if let Some(r) = &rep.run {
                eprintln!(
                    "agent ({}): {} after {} turns",
                    r.strategy,
                    if r.verified {
                        "verified answer"
                    } else {
                        "no verified answer"
                    },
                    r.turns
                );
            }
            println!("{}", serde_json::to_string_pretty(&rep)?);
            0
        }
        Cmd::Query { cypher, params } => derive_cmd::query(&cfg, &cypher, params.as_deref())?,
        Cmd::Models { provider } => {
            for m in folio_llm::list_models(&provider).await? {
                println!("{m}");
            }
            0
        }
    };
    drop(obs);
    std::process::exit(code);
}
