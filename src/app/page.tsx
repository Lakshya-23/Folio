"use client";

import Link from "next/link";
import { useState } from "react";
import { toast } from "sonner";
import {
  RiBarChartBoxLine,
  RiDatabase2Line,
  RiFileCodeLine,
  RiFunctionLine,
  RiGitBranchLine,
  RiLayoutColumnLine,
  RiLoader4Line,
  RiNodeTree,
  RiPlayLine,
  RiSearchLine,
  RiCheckLine,
  RiStackLine,
  type RemixiconComponentType,
} from "@remixicon/react";

import { useLive, useLiveEvents } from "@/components/live";
import { ProvenanceStrip } from "@/components/provenance-strip";
import { Button, buttonVariants } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from "@/components/ui/card";
import { Progress } from "@/components/ui/progress";
import { type DerivedRow, type Job, type SessionRow, enc, post, useResource } from "@/lib/api";
import { type DerivedNode, labelColor } from "@/lib/folio";
import { SESSION_SECTIONS, START_PAGES, SYSTEM_PAGES } from "@/lib/sections";

type Demo = {
  recorded: boolean;
  session: string | null;
  running_job: string | null;
  events: number;
  docs: number;
  questions: number | null;
  agent_turns: number | null;
};
type Status = {
  store: { seed: string; nodes: number; relationships: number; bytes: number; by_label: { label: string; n: number }[] };
};
type Metric = { value: number | null };
type Bench = {
  summary: {
    sample: { world: string; questions: number };
    answer_model: string;
    recipes: Record<string, { backends: Record<string, Record<string, Metric>> }>;
  } | null;
};
type Rule = { name: string; kind: string };

/** The derivation to show: a rule-on-rule value, preferring one that was recomputed after a change. */
function useHero(session: string | null) {
  const rules = useResource<Rule[]>(session ? `/v1/sessions/${enc(session)}/rules` : null);
  const derived = useResource<DerivedRow[]>(session ? `/v1/derived/${enc(session)}` : null);
  const exprs = new Set(rules.data?.filter((r) => r.kind === "expr").map((r) => r.name));
  const pick =
    [...(derived.data ?? [])]
      .filter((d) => d.rule && exprs.has(d.rule))
      .sort((a, b) => (b.version ?? 1) - (a.version ?? 1))[0] ?? derived.data?.[0];
  const tree = useResource<DerivedNode>(session && pick ? `/v1/derived/${enc(session)}/${enc(pick.key)}/explain` : null);
  return { tree: tree.data, reload: () => (rules.reload(), derived.reload()) };
}

const pct = (m?: Metric) => (m?.value === null || m?.value === undefined ? "—" : `${(100 * m.value).toFixed(1)}%`);

function SectionTitle({ title, children }: { title: string; children?: React.ReactNode }) {
  return (
    <div className="flex flex-col gap-1">
      <h2 className="font-heading text-xl font-semibold tracking-tight">{title}</h2>
      {children && <p className="max-w-[68ch] text-muted-foreground">{children}</p>}
    </div>
  );
}

function Problem({
  icon: Icon,
  title,
  children,
  href,
  cta,
}: {
  icon: RemixiconComponentType;
  title: string;
  children: React.ReactNode;
  href: string | null;
  cta: string;
}) {
  return (
    <Card>
      <CardHeader className="flex flex-row items-start gap-3">
        <span className="flex size-10 shrink-0 items-center justify-center rounded-xl bg-primary/10 text-primary">
          <Icon className="size-5" />
        </span>
        <div className="flex flex-col gap-1.5">
          <CardTitle className="text-base">{title}</CardTitle>
          <CardDescription className="leading-relaxed">{children}</CardDescription>
        </div>
      </CardHeader>
      {href && (
        <CardFooter className="mt-auto">
          <Link href={href} className={buttonVariants({ variant: "outline", size: "sm" })}>
            {cta}
          </Link>
        </CardFooter>
      )}
    </Card>
  );
}

const RELATE_USES: { icon: RemixiconComponentType; title: string; text: React.ReactNode }[] = [
  {
    icon: RiDatabase2Line,
    title: "One file holds all memory",
    text: (
      <>
        Relate runs inside the Folio process and keeps everything in a single file, <code>data/folio.rl</code>,
        committed with the code. You can copy it, hand it to another agent, or open it with the <code>relate</code>{" "}
        command-line tool.
      </>
    ),
  },
  {
    icon: RiGitBranchLine,
    title: "Provenance is a path in the graph",
    text: (
      <>
        A derived value points to its inputs with <code>DERIVED_FROM</code>, facts point to their events with{" "}
        <code>EXTRACTED_FROM</code>. One Cypher path pattern, <code>-[:DERIVED_FROM]-&gt;+</code>, finds everything a
        value depends on.
      </>
    ),
  },
  {
    icon: RiSearchLine,
    title: "Vector and full-text search together",
    text: "Recall uses Relate's vector index (local embeddings) and full-text index in one hybrid search, over facts, claims, documents and filed artifacts.",
  },
  {
    icon: RiFileCodeLine,
    title: "Rules compile to Cypher",
    text: "Each rule is stored as a node and compiled to a parameterised Cypher query. Recomputes and agent writes run in Relate transactions.",
  },
];

/** The demo's steps, in the order the demo job runs them. */
const DEMO_STEPS = (d: Demo | null | undefined) => [
  { title: `Load ${d?.docs || "the"} documents`, text: "Venue details, company policies and vendor pages." },
  {
    title: `Read ${d?.events || "the"} events into facts and rules`,
    text: "Bookings, cancellations, headcount changes and policy announcements.",
  },
  {
    title: `Answer ${d?.questions ?? "the"} questions from memory`,
    text: "Counts, current values and policy checks, including after silent changes.",
  },
  { title: "Run the agent on a long task", text: "It plans the offsite, reads documents and cites evidence." },
];

type DemoProgress = { step: number; pct: number; detail: string | null; error: string | null };

/** Where the running demo job is: which step, how far overall, and the step's own count. */
function demoProgress(demo: Demo | null | undefined, job: Job | null, turn: number): DemoProgress {
  if (!job) return { step: -1, pct: 0, detail: null, error: null };
  if (job.status === "failed") return { step: -1, pct: 0, detail: null, error: job.error };
  const p = (job.progress ?? {}) as { stage?: string; batch?: number; of?: number; data?: { index?: number } };
  // Each answered question logs one "✓ …" or "✗ …" line after the "HH:MM:SS " stamp.
  const answered = job.logs.filter((l) => /^[✓✗]/.test(l.slice(9))).length;
  const saving = job.logs.some((l) => l.includes("copying the demo session"));
  const n = demo?.questions ?? 0;
  const turns = demo?.agent_turns ?? 0;
  let step = 0;
  let frac = 0;
  let detail: string | null = null;
  switch (p.stage) {
    case "ingest":
    case "extract":
      step = 1;
      if (p.batch && p.of) {
        frac = (p.batch - 1) / p.of;
        detail = `Batch ${p.batch} of ${p.of}`;
      }
      break;
    case "question":
    case "answer":
      step = 2;
      if (n) {
        frac = answered / n;
        detail = `${answered} of ${n} answered`;
      }
      break;
    case "agent":
      step = 3;
      if (turns && turn) {
        frac = Math.min(turn / turns, 1);
        detail = `Turn ${turn}`;
      }
      break;
  }
  if (saving) {
    step = 3;
    frac = 1;
    detail = "Saving the session";
  }
  return { step, pct: Math.round((100 * (step + frac)) / DEMO_STEPS(demo).length), detail, error: null };
}

function DemoPanel({
  demo,
  loaded,
  running,
  progress,
}: {
  demo: Demo | null | undefined;
  loaded: boolean;
  running: boolean;
  progress: DemoProgress;
}) {
  const steps = DEMO_STEPS(demo);
  const state = (i: number) => (running ? (i < progress.step ? "done" : i === progress.step ? "active" : "todo") : loaded ? "done" : "todo");
  return (
    <Card>
      <CardHeader>
        <CardTitle className="text-base">
          {running ? "Loading the demo" : loaded ? "The demo is loaded" : "What loading the demo does"}
        </CardTitle>
        <CardDescription className="leading-relaxed">
          {loaded && !running
            ? "A sample memory for Larkspur Labs, a made-up company planning a team offsite. It was built in four steps:"
            : "It builds a sample memory for Larkspur Labs, a made-up company planning a team offsite. Model answers recorded earlier are replayed, so it runs in about 15 seconds with no setup."}
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-4">
        <ol className="flex flex-col gap-3">
          {steps.map((s, i) => {
            const st = state(i);
            return (
              <li key={i} className="flex gap-3">
                <span
                  className={`flex size-6 shrink-0 items-center justify-center rounded-full text-xs font-semibold tabular-nums ${
                    st === "done" ? "bg-primary text-primary-foreground" : st === "active" ? "bg-primary/15 text-primary" : "bg-muted text-muted-foreground"
                  }`}
                >
                  {st === "done" ? (
                    <RiCheckLine className="size-3.5" />
                  ) : st === "active" ? (
                    <RiLoader4Line className="size-3.5 animate-spin motion-reduce:animate-none" />
                  ) : (
                    i + 1
                  )}
                </span>
                <div className="flex min-w-0 flex-col">
                  <span className={`text-sm font-medium ${st === "todo" && running ? "text-muted-foreground" : ""}`}>
                    {s.title}
                    {st === "active" && progress.detail && (
                      <span className="font-normal text-muted-foreground"> ({progress.detail})</span>
                    )}
                  </span>
                  <span className="text-sm text-muted-foreground">{s.text}</span>
                </div>
              </li>
            );
          })}
        </ol>
        {running && (
          <div className="flex flex-col gap-1.5">
            <Progress value={progress.pct} aria-label="Demo progress" />
            <span className="text-xs tabular-nums text-muted-foreground">{progress.pct}% done</span>
          </div>
        )}
        {progress.error && <p className="text-sm break-words text-destructive">The demo failed: {progress.error}</p>}
      </CardContent>
    </Card>
  );
}

export default function Introduction() {
  const demo = useResource<Demo>("/v1/demo");
  const status = useResource<Status>("/v1/status");
  const sessions = useResource<SessionRow[]>("/v1/sessions");
  const bench = useResource<Bench>("/v1/bench");
  const demoId = demo.data?.session ?? null;
  const loaded = !!demoId && !!sessions.data?.some((s) => s.id === demoId);
  const hero = useHero(loaded ? demoId : null);
  const [starting, setStarting] = useState(false);
  const [turn, setTurn] = useState(0);
  const { jobs } = useLive();
  const demoJob = jobs.find((j) => j.kind === "demo") ?? null;
  useLiveEvents((e) => setTurn((t) => Math.max(t, Number(e.data.index) || 0)), ["turn"], demoId);
  useLiveEvents(
    (e) => {
      if (e.kind === "job" && e.data.kind === "demo" && e.data.status && e.data.status !== "running") {
        demo.reload();
        sessions.reload();
        hero.reload();
        status.reload();
      }
    },
    ["job"],
  );
  const running = !!demo.data?.running_job || demoJob?.status === "running" || starting;
  const progress = demoProgress(demo.data, demoJob?.status === "done" ? null : demoJob, turn);
  const base = loaded ? `/s/${enc(demoId!)}` : null;
  const q1 = bench.data?.summary?.recipes.q1?.backends;
  const store = status.data?.store;

  async function loadDemo() {
    setStarting(true);
    setTurn(0);
    try {
      await post("/v1/demo");
      demo.reload();
    } catch (e) {
      toast.error((e as Error).message);
    } finally {
      setStarting(false);
    }
  }

  const tour = [
    ...SESSION_SECTIONS.map((s) => ({ ...s, href: base ? `${base}/${s.slug}` : null })),
    { ...START_PAGES[1], href: "/bench" },
  ];

  return (
    <div className="flex flex-col gap-14 pb-10">
      {/* What Folio is, and the demo */}
      <section className="grid items-start gap-8 pt-2 lg:grid-cols-[1.25fr_1fr]">
        <div className="flex flex-col gap-5">
          <h1 className="max-w-[18ch] font-heading text-4xl font-semibold leading-[1.08] tracking-tight sm:text-5xl">
            Agent memory that stays correct when facts change
          </h1>
          <p className="max-w-[60ch] text-lg leading-relaxed text-muted-foreground">
            Folio is a context graph for AI agents, written in Rust and stored in Relate, Neo4j&apos;s embedded graph
            database. It files what an agent learns into a graph, keeps every worked-out value linked to the facts it
            came from, and rebuilds the agent&apos;s prompt from the graph on every turn.
          </p>
          <div className="flex flex-wrap items-center gap-3">
            {base && !running ? (
              <Link href={`${base}/graph`} className={buttonVariants({ size: "lg" })}>
                <RiNodeTree data-icon="inline-start" /> Open the demo
              </Link>
            ) : (
              <Button size="lg" onClick={loadDemo} disabled={running || demo.data?.recorded === false}>
                {running ? (
                  <RiLoader4Line className="animate-spin motion-reduce:animate-none" data-icon="inline-start" />
                ) : (
                  <RiPlayLine data-icon="inline-start" />
                )}
                {running ? `Loading the demo… ${progress.pct}%` : "Load the demo"}
              </Button>
            )}
            <Link href="/bench" className={buttonVariants({ size: "lg", variant: "outline" })}>
              <RiBarChartBoxLine data-icon="inline-start" /> See the benchmark
            </Link>
          </div>
        </div>
        <DemoPanel demo={demo.data} loaded={loaded} running={running} progress={progress} />
      </section>

      {/* The two problems */}
      <section className="flex flex-col gap-5">
        <SectionTitle title="Two problems it solves">
          Long agent tasks fail in two ways. Folio handles both with the same graph.
        </SectionTitle>
        <div className="grid gap-4 md:grid-cols-2">
          <Problem
            icon={RiFunctionLine}
            title="Worked-out facts go stale"
            href={base ? `${base}/derive` : null}
            cta="See the derived values"
          >
            Memory systems store facts but get counts, current values and policy outcomes wrong once things change.
            Folio stores each derived value as a node linked to its inputs, and recomputes it the moment an input
            changes, even when the new event never mentions that value.
          </Problem>
          <Problem
            icon={RiStackLine}
            title="Prompts overflow on long tasks"
            href={base ? `${base}/agent?tab=context` : null}
            cta="See the prompt per turn"
          >
            Agents keep everything in the prompt until they lose track or give up. Folio files what the agent reads
            into the graph and rebuilds a small prompt every turn under a token budget, preferring compact derived
            values over raw history and recalling filed items when needed.
          </Problem>
        </div>
      </section>

      {/* One real derivation */}
      {hero.tree && (
        <section className="flex flex-col gap-5">
          <SectionTitle title="One answer, traced to its sources">
            From the demo: the events that happened, the facts Folio extracted, and the value it worked out from them.
            Every step is a relationship in the graph.
          </SectionTitle>
          <ProvenanceStrip tree={hero.tree} />
        </section>
      )}

      {/* Relate */}
      <section className="flex flex-col gap-5">
        <SectionTitle title="How Folio uses Relate">
          Relate is the only database. Graph, vectors, full-text and the dependency tracking all live in it.
        </SectionTitle>
        <div className="grid gap-4 lg:grid-cols-[1.6fr_1fr]">
          <Card>
            <CardContent className="grid gap-5 sm:grid-cols-2">
              {RELATE_USES.map((u) => (
                <div key={u.title} className="flex gap-3">
                  <u.icon className="mt-0.5 size-5 shrink-0 text-primary" />
                  <div className="flex flex-col gap-1">
                    <h3 className="font-medium">{u.title}</h3>
                    <p className="text-sm leading-relaxed text-muted-foreground">{u.text}</p>
                  </div>
                </div>
              ))}
            </CardContent>
          </Card>
          <Card>
            <CardHeader>
              <CardTitle className="text-base">What is in the store now</CardTitle>
              <CardDescription>
                {store
                  ? `${store.nodes.toLocaleString()} nodes and ${store.relationships.toLocaleString()} relationships.`
                  : "Reading the store…"}
              </CardDescription>
            </CardHeader>
            <CardContent>
              <ul className="flex flex-wrap gap-1.5">
                {(store?.by_label ?? [])
                  .filter((l) => !["Migration", "Session"].includes(l.label))
                  .slice(0, 12)
                  .map((l) => (
                    <li key={l.label} className="flex items-center gap-1.5 rounded-md border px-2 py-1 text-xs">
                      <span className="size-2 rounded-full" style={{ background: labelColor(l.label) }} />
                      {l.label}
                      <span className="tabular-nums text-muted-foreground">{l.n}</span>
                    </li>
                  ))}
              </ul>
            </CardContent>
            {base && (
              <CardFooter className="mt-auto">
                <Link href={`${base}/inspect`} className={buttonVariants({ variant: "outline", size: "sm" })}>
                  Query it in Cypher
                </Link>
              </CardFooter>
            )}
          </Card>
        </div>
      </section>

      {/* Benchmark */}
      <section className="flex flex-col gap-5">
        <SectionTitle title="Benchmark">
          MemDerive is a public benchmark for agent memory over changing data. Every system answers the same questions
          with the same answer model, scored by the benchmark&apos;s own code.
        </SectionTitle>
        <Card>
          <CardContent className="flex flex-col gap-5">
            {q1?.folio && q1.bm25 ? (
              <dl className="grid gap-4 sm:grid-cols-3">
                <div className="flex flex-col gap-1">
                  <dt className="text-sm text-muted-foreground">Answers correct</dt>
                  <dd className="flex items-baseline gap-2">
                    <span className="text-3xl font-semibold tabular-nums">{pct(q1.folio.derivemem_answer_accuracy)}</span>
                    <span className="text-sm text-muted-foreground">
                      Folio, against {pct(q1.bm25.derivemem_answer_accuracy)} for BM25 search
                    </span>
                  </dd>
                </div>
                <div className="flex flex-col gap-1">
                  <dt className="text-sm text-muted-foreground">Answers using an out-of-date value</dt>
                  <dd className="flex items-baseline gap-2">
                    <span className="text-3xl font-semibold tabular-nums">
                      {pct(q1.folio.derivemem_stale_belief_rate)}
                    </span>
                    <span className="text-sm text-muted-foreground">
                      Folio, against {pct(q1.bm25.derivemem_stale_belief_rate)} for BM25 (lower is better)
                    </span>
                  </dd>
                </div>
                <div className="flex flex-col gap-1">
                  <dt className="text-sm text-muted-foreground">Sample</dt>
                  <dd className="text-sm leading-relaxed">
                    {bench.data?.summary?.sample.questions} questions from one world (
                    {bench.data?.summary?.sample.world}), answer model{" "}
                    <code className="text-xs">{bench.data?.summary?.answer_model}</code>. A small sample sized for the
                    free tier, so treat it as indicative.
                  </dd>
                </div>
              </dl>
            ) : (
              <p className="text-sm text-muted-foreground">No benchmark results in bench/results yet.</p>
            )}
          </CardContent>
          <CardFooter>
            <Link href="/bench" className={buttonVariants({ variant: "outline", size: "sm" })}>
              Full results and method
            </Link>
          </CardFooter>
        </Card>
      </section>

      {/* Where everything is */}
      <section className="flex flex-col gap-5">
        <SectionTitle title="Where everything is">
          A suggested tour of the demo session, in order. Each page also explains itself at the top.
        </SectionTitle>
        <Card className="py-2">
          <ol className="divide-y">
            {tour.map((t, i) => (
              <li key={t.label} className="flex flex-wrap items-center gap-x-4 gap-y-2 px-6 py-4">
                <span className="flex size-7 shrink-0 items-center justify-center rounded-full bg-primary/10 text-sm font-semibold tabular-nums text-primary">
                  {i + 1}
                </span>
                <t.icon className="size-5 shrink-0 text-muted-foreground" />
                <div className="flex min-w-0 flex-1 basis-64 flex-col">
                  <span className="font-medium">{t.label}</span>
                  <span className="text-sm leading-relaxed text-muted-foreground">{t.description}</span>
                </div>
                {t.href ? (
                  <Link href={t.href} className={buttonVariants({ variant: "outline", size: "sm" })}>
                    Open {t.label.toLowerCase()}
                  </Link>
                ) : (
                  <span className="text-xs text-muted-foreground">Load the demo first</span>
                )}
              </li>
            ))}
          </ol>
        </Card>
        <div className="grid gap-3 sm:grid-cols-3">
          {SYSTEM_PAGES.map((p) => (
            <Link
              key={p.href}
              href={p.href}
              className="flex gap-3 rounded-xl border bg-card p-4 transition-colors hover:bg-muted/50"
            >
              <p.icon className="mt-0.5 size-5 shrink-0 text-muted-foreground" />
              <div className="flex flex-col gap-0.5">
                <span className="font-medium">{p.label}</span>
                <span className="text-sm leading-relaxed text-muted-foreground">{p.description}</span>
              </div>
            </Link>
          ))}
        </div>
        <p className="flex items-center gap-2 text-sm text-muted-foreground">
          <RiLayoutColumnLine className="size-4" />
          The sidebar has the same pages. Pick a session at the top of &ldquo;Explore a session&rdquo; to switch
          memories.
        </p>
      </section>
    </div>
  );
}
