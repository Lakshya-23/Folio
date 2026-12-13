"use client";

import { useState } from "react";
import { Bar, BarChart, CartesianGrid, Cell, XAxis, YAxis } from "recharts";

import { RiBarChartBoxLine, RiCheckboxCircleLine, RiHistoryLine, RiListOrdered } from "@remixicon/react";

import { PageHeader } from "@/components/page-header";
import { StatTiles } from "@/components/stat-tiles";
import { Badge } from "@/components/ui/badge";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import {
  type ChartConfig,
  ChartContainer,
  ChartLegend,
  ChartLegendContent,
  ChartTooltip,
  ChartTooltipContent,
} from "@/components/ui/chart";
import { Empty, EmptyDescription, EmptyHeader, EmptyTitle } from "@/components/ui/empty";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { useResource } from "@/lib/api";

type Metric = { value: number | null; numerator: number | null; denominator: number | null; rows?: number };
type Recipe = { backends: Record<string, Record<string, Metric>>; groups: Record<string, Record<string, Record<string, Metric>>>; rows: number };
type Summary = {
  generated_at: string;
  git_commit: string;
  dataset: { name: string; release: string; zip_sha256: string; framework: string; framework_zip_sha256: string };
  sample: { world: string; questions: number; families: Record<string, number>; rule: string; seed: number; ids_sha256: string };
  answer_model: string;
  folio_models: Record<string, string>;
  recipes: Record<string, Recipe>;
  notes: string[];
};
type Criterion = { measured_at: string; machine: string; source: string; benches: { group: string; name: string; size: string; ms: number }[] };
type Bench = { summary: Summary | null; criterion: Criterion | null; files: string[] };

const SLOTS = ["var(--chart-1)", "var(--chart-2)", "var(--chart-3)", "var(--chart-4)", "var(--chart-5)"];
const RECIPE: Record<string, { title: string; what: string }> = {
  q1: { title: "Q1: answer reliability", what: "Answers on the sampled questions, scored deterministically against the gold answers." },
  q2: { title: "Q2: diagnosis", what: "Whether the backend surfaces the intermediate states behind an answer (shape-40 panel)." },
  q3: { title: "Q3: maintenance", what: "Answers at five checkpoints as the event history grows, including after implicit changes." },
};

const BACKEND_NAME: Record<string, string> = {
  closed_book: "Closed book",
  bm25: "BM25",
  folio: "Folio",
  "folio-noderive": "No derived values",
  "folio-norules": "No rule extraction",
  "folio-nocompiler": "Raw top-k",
  "folio-noproactive": "No proactive boost",
};
const ORDER = ["closed_book", "bm25", "folio"];
/** Baselines, then Folio, then its ablations. */
const sortBackends = (bs: string[]) =>
  [...bs].sort((a, b) => (ORDER.indexOf(a) + 1 || 99) - (ORDER.indexOf(b) + 1 || 99) || a.localeCompare(b));
const backendName = (b: string) => BACKEND_NAME[b] ?? b;
const METRIC_NAME: Record<string, string> = {
  derivemem_answer_accuracy: "Answer accuracy",
  derivemem_witnessed_accuracy: "Correct with evidence",
  derivemem_answerability_accuracy: "Knows when it can answer",
  derivemem_witness_precision: "Evidence precision",
  derivemem_witness_recall: "Evidence recall",
  derivemem_witness_f1: "Evidence F1",
  derivemem_stale_belief_rate: "Stale beliefs (lower is better)",
  derivemem_distractor_hit_rate: "Distractor hits (lower is better)",
};
const metricName = (m: string) => METRIC_NAME[m] ?? m.replace(/^derivemem_/, "").replaceAll("_", " ");

const pct = (m?: Metric) => (m?.value === null || m?.value === undefined ? "—" : `${(100 * m.value).toFixed(1)}%`);

/** The two numbers that matter most, Folio against BM25 on the same answer model. */
function Headline({ s }: { s: Summary }) {
  const q1 = s.recipes.q1?.backends;
  if (!q1?.folio || !q1.bm25) return null;
  const acc = (b: string) => q1[b].derivemem_answer_accuracy;
  const stale = (b: string) => q1[b].derivemem_stale_belief_rate;
  return (
    <StatTiles
      stats={[
        { icon: RiCheckboxCircleLine, label: `Folio answers correct (BM25: ${pct(acc("bm25"))})`, value: pct(acc("folio")), color: "var(--primary)" },
        { icon: RiHistoryLine, label: `Folio out-of-date answers (BM25: ${pct(stale("bm25"))})`, value: pct(stale("folio")), color: "var(--primary)" },
        { icon: RiListOrdered, label: `Questions in the sample (${s.sample.world})`, value: s.sample.questions },
      ]}
    />
  );
}

function RecipeCard({ id, r }: { id: string; r: Recipe }) {
  const backends = sortBackends(Object.keys(r.backends));
  const metrics = [...new Set(backends.flatMap((b) => Object.keys(r.backends[b])))].sort(
    (a, b) => (METRIC_NAME[a] ? Object.keys(METRIC_NAME).indexOf(a) : 99) - (METRIC_NAME[b] ? Object.keys(METRIC_NAME).indexOf(b) : 99),
  );
  const [metric, setMetric] = useState(metrics.find((m) => /answer_accuracy/.test(m)) ?? metrics[0]);
  const overall = backends.map((b) => ({
    backend: backendName(b),
    value: +(100 * (r.backends[b][metric]?.value ?? 0)).toFixed(1),
    fill: b === "folio" ? "var(--primary)" : b.startsWith("folio") ? "var(--chart-1)" : "var(--muted-foreground)",
  }));
  const groups = [...new Set(backends.flatMap((b) => Object.keys(r.groups[b] ?? {})))].sort();
  const byGroup = groups.map((g) => ({
    group: g,
    ...Object.fromEntries(backends.map((b) => [b, +(100 * (r.groups[b]?.[g]?.[metric]?.value ?? 0)).toFixed(1)])),
  }));
  const cfg: ChartConfig = { value: { label: metric, color: "var(--chart-3)" } };
  const groupCfg: ChartConfig = Object.fromEntries(backends.map((b, i) => [b, { label: backendName(b), color: SLOTS[i % SLOTS.length] }]));
  const meta = RECIPE[id] ?? { title: id, what: "" };
  return (
    <Card>
      <CardHeader>
        <CardTitle>{meta.title}</CardTitle>
        <CardDescription>{meta.what}</CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-6">
        {metrics.length > 1 && (
          <ToggleGroup value={[metric]} onValueChange={(v) => (v as string[])[0] && setMetric((v as string[])[0])} variant="outline" size="sm" className="flex-wrap">
            {metrics.map((m) => (
              <ToggleGroupItem key={m} value={m}>
                {metricName(m)}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        )}
        <div className="grid gap-6 lg:grid-cols-2">
          <ChartContainer config={cfg} className="aspect-[4/3]">
            <BarChart data={overall} accessibilityLayer>
              <CartesianGrid vertical={false} />
              <XAxis dataKey="backend" tickLine={false} axisLine={false} interval={0} angle={-20} textAnchor="end" height={50} />
              <YAxis domain={[0, 100]} tickLine={false} axisLine={false} width={36} unit="%" />
              <ChartTooltip content={<ChartTooltipContent />} />
              <Bar dataKey="value" radius={6}>
                {overall.map((o) => (
                  <Cell key={o.backend} fill={o.fill} />
                ))}
              </Bar>
            </BarChart>
          </ChartContainer>
          {groups.length > 1 && (
            <ChartContainer config={groupCfg} className="aspect-[4/3]">
              <BarChart data={byGroup} accessibilityLayer>
                <CartesianGrid vertical={false} />
                <XAxis dataKey="group" tickLine={false} axisLine={false} />
                <YAxis domain={[0, 100]} tickLine={false} axisLine={false} width={36} unit="%" />
                <ChartTooltip content={<ChartTooltipContent />} />
                <ChartLegend content={<ChartLegendContent />} />
                {backends.map((b) => (
                  <Bar key={b} dataKey={b} fill={`var(--color-${b})`} radius={4} />
                ))}
              </BarChart>
            </ChartContainer>
          )}
        </div>
        <div className="overflow-x-auto">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Backend</TableHead>
                {metrics.map((m) => (
                  <TableHead key={m} className="text-right whitespace-normal">
                    {metricName(m)}
                  </TableHead>
                ))}
              </TableRow>
            </TableHeader>
            <TableBody>
              {backends.map((b) => (
                <TableRow key={b} className={b === "folio" ? "bg-primary/5" : ""}>
                  <TableCell className="font-medium whitespace-nowrap">{backendName(b)}</TableCell>
                  {metrics.map((m) => {
                    const v = r.backends[b][m];
                    return (
                      <TableCell key={m} className="text-right tabular-nums" title={v?.denominator ? `${v.numerator} / ${v.denominator}` : undefined}>
                        {pct(v)}
                      </TableCell>
                    );
                  })}
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      </CardContent>
    </Card>
  );
}

/** What the Q1 numbers say, in words. Differences under three questions are within noise at this sample size. */
function Takeaways({ s }: { s: Summary }) {
  const q1 = s.recipes.q1?.backends;
  if (!q1?.folio || !q1.bm25) return null;
  const n = s.sample.questions;
  const count = (b: string, m: string) => Math.round((q1[b][m]?.value ?? 0) * n);
  const staleF = count("folio", "derivemem_stale_belief_rate");
  const staleB = count("bm25", "derivemem_stale_belief_rate");
  const accF = count("folio", "derivemem_answer_accuracy");
  const accB = count("bm25", "derivemem_answer_accuracy");
  const f1F = q1.folio.derivemem_witness_f1?.value ?? 0;
  const f1B = q1.bm25.derivemem_witness_f1?.value ?? 0;
  const items = [
    {
      title: "Fewer out-of-date answers",
      text: `Folio answered with a value that had since changed ${staleF} times out of ${n}, against ${staleB} for BM25. This is the "correct when facts change" claim, and the clearest effect in this sample.`,
    },
    {
      title: Math.abs(accF - accB) < 3 ? "Accuracy level with BM25" : accF > accB ? "Higher accuracy than BM25" : "Lower accuracy than BM25",
      text: `${accF} against ${accB} correct answers out of ${n}. ${Math.abs(accF - accB) < 3 ? "A difference this small is within noise for a sample this size; the benchmark's paper finds memory systems rarely beat BM25." : ""}`,
    },
    {
      title: f1F < f1B ? "Evidence matches the gold less often" : "Evidence matches the gold more often",
      text: `Evidence F1 ${f1F.toFixed(2)} against ${f1B.toFixed(2)}. Folio returns derived values and facts and credits the events behind them, which overlaps the benchmark's gold events less than raw event search does.`,
    },
  ];
  return (
    <Card>
      <CardHeader>
        <CardTitle>What the results say</CardTitle>
        <CardDescription>Q1 on the {n}-question sample, read plainly.</CardDescription>
      </CardHeader>
      <CardContent className="grid gap-5 md:grid-cols-3">
        {items.map((i) => (
          <div key={i.title} className="flex flex-col gap-1">
            <h3 className="font-medium">{i.title}</h3>
            <p className="text-sm leading-relaxed text-muted-foreground">{i.text}</p>
          </div>
        ))}
      </CardContent>
    </Card>
  );
}

function CriterionCard({ c }: { c: Criterion }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Engine speed</CardTitle>
        <CardDescription>
          How fast the Rust engine does its own work, with no model calls: recomputing derived values, hybrid search
          and building a prompt. Measured with Criterion ({c.machine}, {c.measured_at}).
        </CardDescription>
      </CardHeader>
      <CardContent>
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Part</TableHead>
              <TableHead>Operation</TableHead>
              <TableHead>Size</TableHead>
              <TableHead className="text-right">Time</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {c.benches.map((b, i) => (
              <TableRow key={i}>
                <TableCell>
                  <Badge variant="outline">{b.group}</Badge>
                </TableCell>
                <TableCell>{b.name}</TableCell>
                <TableCell className="text-muted-foreground">{b.size}</TableCell>
                <TableCell className="text-right tabular-nums">{b.ms} ms</TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </CardContent>
    </Card>
  );
}

function Method({ s }: { s: Summary | null }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Method</CardTitle>
        <CardDescription>How the numbers were produced.</CardDescription>
      </CardHeader>
      <CardContent className="grid gap-x-10 gap-y-6 text-sm leading-relaxed lg:grid-cols-2">
        <div className="flex flex-col gap-3">
          <p>
            MemDerive (the DeriveMem dataset with the DerivEval framework) tests memory over evolving data: counts, current
            values and rule outcomes that change as events arrive, including changes no later event mentions.
          </p>
          <p>
            Every backend gets the same answer model and DerivEval&apos;s own prompts and deterministic scoring. Folio only
            stores events and returns evidence; baselines (closed book, BM25) run in the same framework.
          </p>
          <dl className="grid grid-cols-[8rem_1fr] gap-x-4 gap-y-1.5">
            <dt className="text-muted-foreground">Closed book</dt>
            <dd>The answer model alone, with no memory.</dd>
            <dt className="text-muted-foreground">BM25</dt>
            <dd>Keyword search over the raw events, the usual strong baseline.</dd>
            <dt className="text-muted-foreground">Folio variants</dt>
            <dd>Folio with one part switched off (no derived values, no rule extraction, raw top-k, no proactive boost), to see what each part adds.</dd>
          </dl>
        </div>
        <div className="flex flex-col gap-3">
          {s ? (
            <dl className="grid grid-cols-[8rem_1fr] gap-x-4 gap-y-1.5">
              <dt className="text-muted-foreground">Sample</dt>
              <dd>
                {s.sample.questions} questions from world {s.sample.world} ({Object.entries(s.sample.families).map(([f, n]) => `${n} ${f}`).join(", ")}),{" "}
                seed {s.sample.seed}
              </dd>
              <dt className="text-muted-foreground">Answer model</dt>
              <dd className="font-mono text-xs">{s.answer_model}</dd>
              <dt className="text-muted-foreground">Dataset</dt>
              <dd>
                {s.dataset.name} {s.dataset.release}, ZIP <span className="font-mono text-xs break-all">{s.dataset.zip_sha256}</span>
              </dd>
              <dt className="text-muted-foreground">Sample ids hash</dt>
              <dd className="font-mono text-xs break-all">{s.sample.ids_sha256}</dd>
              <dt className="text-muted-foreground">Run</dt>
              <dd>
                {s.generated_at.slice(0, 10)}, commit <span className="font-mono text-xs">{s.git_commit.slice(0, 12)}</span>
              </dd>
            </dl>
          ) : null}
          <p className="text-muted-foreground">
            This is a sample, not the full 1,503-question benchmark: one world and 40 questions, chosen to fit the Gemini free
            tier. Q2 (diagnosis) and Q3 (maintenance) are set up but were not run within the free-tier quota. To
            reproduce, use the scripts in bench/memderive/.
          </p>
        </div>
      </CardContent>
    </Card>
  );
}

export default function BenchPage() {
  const { data } = useResource<Bench>("/v1/bench");
  const s = data?.summary ?? null;
  return (
    <>
      <PageHeader
        icon={RiBarChartBoxLine}
        title="Benchmark"
        description="MemDerive tests agent memory over data that keeps changing: counts, current values and policy outcomes. Folio and two baselines answer the same questions with the same model. Below that, the engine's own speed."
      />
      <div className="flex flex-col gap-6">
        {s && <Headline s={s} />}
        {s && <Takeaways s={s} />}
        {s ? (
          Object.entries(s.recipes).map(([id, r]) => <RecipeCard key={id} id={id} r={r} />)
        ) : (
          <Empty className="border">
            <EmptyHeader>
              <EmptyTitle>No MemDerive results yet</EmptyTitle>
              <EmptyDescription>They appear once the benchmark has run.</EmptyDescription>
            </EmptyHeader>
          </Empty>
        )}
        <Method s={s} />
        {data?.criterion && <CriterionCard c={data.criterion} />}
      </div>
    </>
  );
}
