# Folio
A context graph that keeps AI agents' memory organised, correct, and provable.

## Use case
Agents on long tasks fail in two ways. They stuff everything into the prompt until it overflows, lose track and give
up early. And they get **worked-out facts** wrong: counts, current values and "does this rule apply" answers that
change as new events arrive, often through an event that never mentions the value (a cancelled room silently ends a
free-breakfast deal).

Folio keeps an agent's memory in a graph. Facts extracted from events, rules, and the values those rules compute are
all nodes. A derived value is linked to every fact it was computed from, so when a fact changes, Folio recomputes
exactly what depended on it and can show the chain back to the source event. The agent's prompt is rebuilt from the
graph every turn under a token budget, preferring those small, exact derived values over raw history; everything else
is filed and recalled on demand.

It is for engineers building research, operations or coding agents that run long, multi-step tasks and need memory
that stays correct and explainable. Use it as a Rust library, an HTTP service, an MCP server for Claude Code, or
through its website.

The relationships that matter:
- `DERIVED_FROM` (derived value → the facts and values it was computed from) and `COMPUTED_BY` (→ its rule)
- `SUPERSEDES` (new fact → the fact it replaced) and `EXTRACTED_FROM` (fact or rule → its source event)
- `SUPPORTED_BY` / `CONTRADICTED_BY` (claim → quoted evidence) and `FROM` (evidence → document)
- `INCLUDED` (context snapshot → each item that was in a turn's prompt, with section, rank, tokens and reason)
- `RECALLED`, `READ`, `PRODUCED`, `FILED_FROM`, `RESULT_OF` (what each turn and sub-agent read, wrote and filed)
- `DECOMPOSES` (goal → subgoals) and `BASED_ON` (decision → what it was based on)

## How it uses Relate
- **Mode:** single file (`data/folio.rl`, a Relate `.rl` bundle), opened with Relate's embedded Rust API.
- **Why this mode:** one portable file per memory. Judges can open it with the `relate` CLI, an agent's memory can
  be handed to another agent or model, a session can be exported as its own `.rl`, and the website and Claude Code
  can share one store through one server. Writes are durable through Relate's write-ahead log inside the bundle.
- **What the graph models:** sessions, goals and subgoals; events; entities; facts with validity and supersession;
  rules (as validated JSON specs, never generated Cypher); derived values with their dependency edges; claims,
  evidence and documents; agent turns, context snapshots and what each included; filed artifacts; search queries
  and dead ends; strategy statistics and agent decisions.

## Setup and run
Prerequisites: [Rust](https://rustup.rs) (the toolchain version is pinned in `rust-toolchain.toml`) and Node.js 20.9 or
newer. Optional: the [Relate CLI](https://relatedb.ai) to inspect the store.

```bash
git clone <this repo> && cd folio
npm install
npm run dev
```

Open http://localhost:3000. `npm run dev` starts the Rust API (`folio serve`) and the website together. The first
start compiles the Rust server, which takes a few minutes; the page shows "Starting backend…" until it is ready.
After that, everything happens on the website:

- **Run the demo, no key needed:** press **Load the demo** on the first page, then **Open the demo**. It replays
  recorded model calls for a synthetic team offsite (134 events, 30 documents, 16 questions with known answers, one long agent task).
- **Live mode:** `npm run dev` creates `.env` from `.env.example` if it is missing. Put the key of each provider you
  use in it (`GEMINI_API_KEY`, `OPENAI_API_KEY` or `ANTHROPIC_API_KEY`), then press **Reload .env** in
  Setup › Keys and status. No restart needed.
- **Models are configuration, not code.** Each role gets a `provider/model` (provider = `gemini`, `openai` or
  `anthropic`), picked in Setup › Models and limits and saved to `folio.toml`. The shipped `folio.toml` uses the Gemini free tier, the
  tested setup. Free-tier quotas are per model, so the high-volume roles use the flash-lite models (500 requests/day
  each) and the low-volume roles use the flash models (20/day each):

  | Role | Default | Does |
  |---|---|---|
  | orchestrator | `gemini/gemini-3.5-flash-lite` | plans tasks, runs the single-agent strategies |
  | subagent | `gemini/gemini-3.5-flash-lite` | works on one subgoal (isolate strategy) |
  | extractor | `gemini/gemini-3.1-flash-lite` | turns events into facts and rules |
  | answer | `gemini/gemini-3.6-flash` | answers questions from memory |
  | classifier | `gemini/gemini-3.5-flash` | checks for give-ups when the heuristics are unsure |
  | judge | `gemini/gemini-3.5-flash` | reserved for benchmark judging |

  The bundled demo pins its own models in `demo/demo.toml`: the extractor there is `gemini-3.5-flash` (the demo is only
  12 extraction calls, and the lite model skipped facts such as team membership) and answers use
  `gemini-3.5-flash-lite`.

- **Claude Code (MCP):** with the website running, `claude mcp add --transport http folio http://127.0.0.1:8787/mcp`.
  Setup › Use from Claude Code shows the exact commands with copy buttons.
- **Everything else** is a button on the website. Each session has five pages: **Graph** (events → facts → derived
  values → rules, click any node to trace where it came from), **Derived values** (values, rules, try a change by
  hand), **Memory** (ask a question, what Folio knows, add events), **Agent** (run a task, last run, the prompt per
  turn) and **Inspect** (read-only Cypher, search and prompt, export). A CLI exists too:
  `cargo run --release -p folio-cli -- --help`.

## Where the data lives
`data/folio.rl` is the committed store, built from Folio's own synthetic demo scenario by `folio demo --record`.
The website works on a copy, `.folio/folio.rl` (created from `data/folio.rl` on first start, gitignored), so clicking
around never changes the committed file. Explore it with the Relate CLI:

```bash
relate -d data/folio.rl "MATCH (n) RETURN labels(n)[0] AS label, count(*) AS n ORDER BY n DESC"
relate -d data/folio.rl "MATCH (d:Derived {session: 'demo'}) RETURN d.key, d.value_json ORDER BY d.key"
relate -d data/folio.rl "MATCH (d:Derived {key: 'free_breakfast:RES-PLAT'})-[:DERIVED_FROM]->+(f:Fact)-[:EXTRACTED_FROM]->(e:Event) RETURN f.text, e.text"
relate -d data/folio.rl "MATCH (new:Fact)-[:SUPERSEDES]->(old:Fact) RETURN old.text, new.text LIMIT 10"
```
(Derived keys come from the extracted rules; the first two queries show which keys exist.)

## Architecture

```
 browser ── http://localhost:3000 ──► Next.js website (src/app)
                                          │  /v1/* proxied (REST + server-sent events)
 Claude Code ── MCP /mcp ─────┐           ▼
                              └────► folio serve  (axum, crates/folio-api)
                                     │  jobs, live events, settings, status, read-only Cypher, exports
                                     ▼
          ┌──────────── folio-agents ─────────────┐
          │ memory mode: ingest → extract → ask    │   folio-llm: genai providers, one shared rate
          │ agent: plan → strategy (UCB1) →        │──► limiter per model, replay cache (demo/replay)
          │   sub-agents | single agent → verify   │
          │ give-up detector, demo runner          │   folio-obs: tracing → JSONL file, LangSmith (OTLP)
          └──────┬───────────────┬─────────────────┘
                 ▼               ▼
         folio-context      folio-derive
         compile prompt     rules → Cypher, incremental
         fold, recall       recompute over DERIVED_FROM
                 └──────┬────────┘
                        ▼
                 folio-graph  ──►  Relate (embedded), single file .folio/folio.rl
                 typed nodes/edges, migrations, embeddings (fastembed), hybrid search
```

## Relate capabilities used
- Embedded Rust API (`relate` crate): one process owns the store, many connections, explicit transactions
  (retried on write conflicts), parameterized Cypher only.
- Single-file `.rl` store with checkpointing; read-only opens for the CLI and status checks.
- Versioned migrations: uniqueness constraints and lookup indexes.
- Vector indexes on embeddings, filtered by session inside the `SEARCH` call; full-text indexes; Folio fuses both
  with reciprocal rank fusion for recall, document search and memory answers.
- Quantified path patterns (`-[:DERIVED_FROM]->+`) to mark everything downstream of a changed fact stale and to find
  the source events behind a derived value; `COUNT { }` / `EXISTS { }` subqueries in the verifier and compiler.
- `MERGE` for idempotent ingest (events keyed by id) and statistics.
- Query classification (`classify_wire`) to keep the website's Cypher box strictly read-only.
- The `relate` CLI to inspect the committed store.

## Benchmark results
**Method.** MemDerive (the DeriveMem dataset with the DerivEval framework) tests memory
over evolving data. Every backend gets the same answer model and DerivEval's own prompts and deterministic scoring;
Folio only ingests events and returns evidence. Baselines: closed book and BM25. Ablations: no derived values, no
rule extraction, no compiled ranking (raw top-k), no proactive boost. Q1 = answer reliability, Q2 = diagnosis
(shape-40 panel), Q3 = maintenance over five checkpoints.

**Sample-size caveat.** To fit the Gemini free tier this is a sample: one world (`tripops_w1`) and 40 questions
(8 per family, seed 7, id list hashed in `bench/memderive/subset.json`), not the full 1,503-question benchmark. Treat
the numbers as indicative.

**Results (Q1, 2026-12-12).** Answer model `gemini-3.1-flash-lite` for every backend; Folio's extractor is the same
model. 40 questions, so one question is 2.5 points: only differences of several questions mean anything.

| Backend | Answer accuracy | Stale beliefs (lower is better) | Evidence F1 vs gold derivation |
|---|---|---|---|
| Closed book (no memory) | 15.0% (6/40) | 0.0% | 0.07 |
| BM25 over events | 47.5% (19/40) | 22.5% (9/40) | 0.47 |
| **Folio** | **50.0% (20/40)** | **7.5% (3/40)** | 0.20 |
| Folio, no derived values | 47.5% | 5.0% | 0.17 |
| Folio, no rule extraction | 47.5% | 7.5% | 0.33 |
| Folio, raw top-k (no compiled ranking) | 47.5% | 5.0% | 0.17 |
| Folio, no proactive boost | 45.0% | 7.5% | 0.18 |

What this shows, honestly:
- **Stale beliefs drop by two thirds** against BM25 (3 vs 9 of 40): answers that used a value which had since
  changed. That is the "correct when the facts change" claim, and the one clear effect at this sample size.
- **Accuracy is level with BM25** (one question apart, within noise), in line with the paper's finding that memory
  systems struggle to beat BM25 on this benchmark; the ablations are all within two questions of each other, so
  this sample cannot rank them.
- **Evidence matching is weaker than BM25's**: Folio returns derived values and facts, and credits the events behind
  them, which overlaps the benchmark's gold witness events less than BM25's raw event hits do.

All aggregates, with the dataset ZIP hash, sample id hash, models and commit, are in
[`bench/results/summary.json`](bench/results/summary.json) and on the website's Benchmark page. The dataset is not
included; the scripts in `bench/memderive/` download it and reproduce the run. Q2 (diagnosis) was started but
paused partway through the BM25 half when the answer model's daily free-tier quota ran out, so it has no results yet.
Q3 (maintenance over checkpoints) is configured and not yet run.

**Engine speed** (criterion, release build, no model calls):

| Operation | Size | Time |
|---|---|---|
| Derive: incremental recompute after 2 fact changes | 600 facts | 43 ms |
| Derive: full recompute | 600 facts | 917 ms |
| Hybrid search (vector + full-text + fusion, top 10) | 5,000 docs | 3.5 ms |
| Compile one turn's context (with snapshot write) | 200 derived values, 100 claims | ~101 ms |

## Observability
Every model call, context compile, fold, recall, Derive recompute, give-up check, strategy choice and verification is
a `tracing` span with OpenTelemetry GenAI attribute names (`invoke_agent`, `execute_tool`, `chat`,
`gen_ai.usage.input_tokens`, …) plus Folio's own (`folio.context.compile`, `folio.derive.recompute`,
`folio.giveup.detected`, `folio.strategy.select`, …). Spans always go to `traces/folio-traces.jsonl`, which the
website's Traces page shows live; with `LANGSMITH_API_KEY` in `.env` they also go to LangSmith over OTLP. Prompt
and response text is not recorded unless you turn it on in Setup › Models and limits. Keys are never logged or shown.

## Third-party tools and libraries
- Rust: tokio, tokio-stream, futures, async-trait, serde, schemars, toml and toml_edit, thiserror, anyhow, clap,
  axum, tower-http, genai (Gemini, OpenAI and Anthropic clients), fastembed (local BGE-small embeddings), rmcp (MCP server), tracing and the OpenTelemetry crates, arc-swap,
  dotenvy, sha2, hex, uuid, chrono, criterion.
- Website: Next.js, React, Tailwind CSS, shadcn/ui on Base UI, Remix Icon, React Flow, Recharts, sonner,
  next-themes, concurrently.
- Storage: [Relate](https://relatedb.ai). Benchmark: DeriveMem and DerivEval (not included), uv.

## AI assistance
Folio was built with AI assistance: Claude Code wrote much of the code and documentation under the author's
direction.

## Providers
Folio supports three providers through genai: **Google Gemini**, **OpenAI** and **Anthropic**. No model names are
built into the code: pick a provider and model per role in Setup › Models and limits (the "List models" button asks the provider which
models your key can use), and put that provider's key in `.env` (`GEMINI_API_KEY`, `OPENAI_API_KEY`,
`ANTHROPIC_API_KEY`). Tested with the Gemini free tier; OpenAI and Anthropic are supported but untested.

## Limitations
- The benchmark is a sample (one world, 40 questions), not the full MemDerive benchmark.
- No parallel attempts: one run of the agent per task, without voting across attempts.
- Tested with a single provider (Gemini free tier); OpenAI and Anthropic are untested.
- No real test suite: only a handful of smoke tests (graph, Derive, replay cache, memory); the rest was checked by
  hand through the website and the CLI.
