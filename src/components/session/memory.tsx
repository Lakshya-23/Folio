"use client";

import { useMemo, useState } from "react";
import { toast } from "sonner";
import { RiQuestionLine, RiUploadLine } from "@remixicon/react";

import { DemoAnswers, type QResult } from "@/components/demo-answers";
import { DerivationTree } from "@/components/derivation-tree";
import { useJob, useLiveRefresh } from "@/components/live";
import { JobStatus } from "@/components/session/job-status";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Field, FieldDescription, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import { useUrlTab } from "@/hooks/use-url-tab";
import { type Job, enc, post, useResource } from "@/lib/api";
import { type DerivedNode, short } from "@/lib/folio";

type EventIn = { id?: string; text: string; occurred_at?: string; source?: string };
type Fact = {
  id: string; subject: string; predicate: string; object: string | null; value_num: number | null; active: boolean | null;
  negated: boolean | null; valid_from: string | null; valid_to: string | null; event: string | null; event_text: string | null;
};
type Gathered = { label: string; id?: string; key?: string; value?: unknown; text?: string; tree?: DerivedNode | null };
type AskResult = { question: string; answer: { answer: string; gathered: Gathered[]; tokens_used: number; latency_ms: number } };

const EXAMPLE = `{"id": "e1", "occurred_at": "2026-05-04T09:00:00Z", "text": "Reservation RES-1 created with rooms 101 and 102."}
{"id": "e2", "occurred_at": "2026-05-05T10:00:00Z", "text": "Room 103 added to RES-1."}
{"id": "e3", "occurred_at": "2026-05-05T11:00:00Z", "text": "Hotel policy: reservations with 3 or more rooms get free breakfast."}
{"id": "e4", "occurred_at": "2026-05-08T16:00:00Z", "text": "Room 102 on RES-1 was cancelled."}`;

/** JSONL lines, or plain text lines (one event each, timestamped now). */
function parseEvents(text: string): { events: EventIn[]; bad: number } {
  let bad = 0;
  const events: EventIn[] = [];
  for (const line of text.split("\n").map((l) => l.trim()).filter(Boolean)) {
    if (line.startsWith("{")) {
      try {
        const e = JSON.parse(line) as EventIn;
        if (typeof e.text === "string" && e.text.trim()) events.push(e);
        else bad++;
      } catch {
        bad++;
      }
    } else {
      events.push({ text: line });
    }
  }
  return { events, bad };
}

function IngestCard({ session }: { session: string }) {
  const [text, setText] = useState("");
  const [one, setOne] = useState({ text: "", at: "", source: "" });
  const [tab, setTab] = useState("paste");
  const [rules, setRules] = useState(true);
  const [jobId, setJobId] = useState<string | null>(null);
  const job = useJob(jobId);
  const parsed = useMemo(() => parseEvents(text), [text]);
  const running = job?.status === "running";
  const result = job?.status === "done" ? (job.result as Record<string, number | string[]>) : null;

  async function ingest(events: EventIn[]) {
    try {
      const r = await post<{ job: Job }>(`/v1/sessions/${enc(session)}/ingest`, { events, extract_rules: rules });
      setJobId(r.job.id);
    } catch (e) {
      toast.error((e as Error).message);
    }
  }

  return (
    <Card>
      <CardHeader>
        <CardTitle>Add events</CardTitle>
        <CardDescription>
          An event is something that happened, such as a booking or a cancellation. The extractor model reads each
          event and stores the facts (and any policy rules) it states; derived values then update by themselves. Needs
          a model key.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-4">
        <Tabs value={tab} onValueChange={(v) => setTab(String(v))}>
          <TabsList>
            <TabsTrigger value="paste">Paste</TabsTrigger>
            <TabsTrigger value="one">One event</TabsTrigger>
          </TabsList>
          <TabsContent value="paste" className="flex flex-col gap-3 pt-2">
            <Textarea
              value={text}
              onChange={(e) => setText(e.target.value)}
              placeholder={EXAMPLE}
              className="min-h-40 font-mono text-xs"
            />
            <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
              <span>
                One JSON object per line (<code>text</code>, optional <code>id</code>, <code>occurred_at</code>,{" "}
                <code>source</code>), or plain sentences.
              </span>
              <label className="inline-flex cursor-pointer items-center gap-1 underline underline-offset-4">
                <RiUploadLine className="size-3.5" /> Load a .jsonl file
                <input
                  type="file"
                  accept=".jsonl,.json,.txt"
                  className="sr-only"
                  onChange={async (e) => {
                    const f = e.target.files?.[0];
                    if (f) setText(await f.text());
                  }}
                />
              </label>
              <button className="underline underline-offset-4" onClick={() => setText(EXAMPLE)}>
                Use the example
              </button>
            </div>
            <Button className="self-start" disabled={running || parsed.events.length === 0} onClick={() => ingest(parsed.events)}>
              Ingest {parsed.events.length || ""} event{parsed.events.length === 1 ? "" : "s"}
            </Button>
            {parsed.bad > 0 && <p className="text-xs text-destructive">{parsed.bad} line(s) are not valid JSON events and will be skipped.</p>}
          </TabsContent>
          <TabsContent value="one" className="pt-2">
            <FieldGroup>
              <Field>
                <FieldLabel htmlFor="ev-text">What happened</FieldLabel>
                <Textarea id="ev-text" value={one.text} onChange={(e) => setOne({ ...one, text: e.target.value })} placeholder="Room 104 added to RES-1." />
              </Field>
              <div className="grid gap-4 sm:grid-cols-2">
                <Field>
                  <FieldLabel htmlFor="ev-at">When</FieldLabel>
                  <Input id="ev-at" type="datetime-local" value={one.at} onChange={(e) => setOne({ ...one, at: e.target.value })} />
                  <FieldDescription>Empty means now.</FieldDescription>
                </Field>
                <Field>
                  <FieldLabel htmlFor="ev-src">Source</FieldLabel>
                  <Input id="ev-src" value={one.source} onChange={(e) => setOne({ ...one, source: e.target.value })} placeholder="email" />
                </Field>
              </div>
              <Button
                className="self-start"
                disabled={running || !one.text.trim()}
                onClick={() =>
                  ingest([{ text: one.text, occurred_at: one.at ? new Date(one.at).toISOString() : undefined, source: one.source || undefined }])
                }
              >
                Ingest event
              </Button>
            </FieldGroup>
          </TabsContent>
        </Tabs>
        <label className="flex items-center gap-2 text-sm">
          <Switch checked={rules} onCheckedChange={setRules} />
          Extract rules from the text (for example “3 or more rooms get free breakfast”)
        </label>
        <JobStatus job={job} />
        {result && (
          <p className="text-sm">
            Stored {String(result.events)} events: {String(result.facts)} facts ({String(result.superseded)} superseded),{" "}
            {(result.rules_added as string[]).length} rules added
            {(result.rules_rejected as string[]).length ? `, ${(result.rules_rejected as string[]).length} rejected` : ""},{" "}
            {String(result.derived_changed)} derived values changed.
          </p>
        )}
      </CardContent>
    </Card>
  );
}

function Answer({ r }: { r: AskResult }) {
  const derived = r.answer.gathered.filter((g) => g.label === "Derived");
  const rest = r.answer.gathered.filter((g) => g.label !== "Derived");
  return (
    <div className="flex flex-col gap-3 rounded-xl border p-4">
      <div className="flex items-start gap-2">
        <RiQuestionLine className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
        <span className="text-sm text-muted-foreground">{r.question}</span>
      </div>
      <p className="text-base leading-relaxed">{r.answer.answer}</p>
      <p className="text-xs text-muted-foreground">
        From {r.answer.gathered.length} items, {r.answer.tokens_used} tokens, {(r.answer.latency_ms / 1000).toFixed(1)}s.
      </p>
      {derived.length > 0 && (
        <div className="flex flex-col gap-2">
          <span className="text-sm font-medium">Derived values used</span>
          {derived.map((d) => (d.tree ? <DerivationTree key={d.key} node={d.tree} depth={1} /> : null))}
        </div>
      )}
      {rest.length > 0 && (
        <details className="text-sm">
          <summary className="cursor-pointer text-muted-foreground">Facts and events shown to the model ({rest.length})</summary>
          <ul className="mt-2 flex flex-col gap-1">
            {rest.map((g, i) => (
              <li key={`${g.id}-${i}`} className="flex gap-2">
                <Badge variant="outline">{g.label}</Badge>
                <span className="text-muted-foreground">{g.text}</span>
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}

function AskCard({ session, examples }: { session: string; examples: string[] }) {
  const [q, setQ] = useState("");
  const [asOf, setAsOf] = useState("");
  const [useDerived, setUseDerived] = useState(true);
  const [jobId, setJobId] = useState<string | null>(null);
  const [history, setHistory] = useState<AskResult[]>([]);
  const job = useJob(jobId);
  const latest = job?.status === "done" ? (job.result as AskResult) : null;
  if (latest && history[0] !== latest && !history.includes(latest)) setHistory([latest, ...history].slice(0, 10));

  async function ask(e: React.FormEvent) {
    e.preventDefault();
    try {
      const r = await post<{ job: Job }>(`/v1/sessions/${enc(session)}/ask`, {
        question: q,
        use_derived: useDerived,
        as_of: asOf ? new Date(asOf).toISOString() : undefined,
      });
      setJobId(r.job.id);
    } catch (err) {
      toast.error((err as Error).message);
    }
  }
  return (
    <Card>
      <CardHeader>
        <CardTitle>Ask a question</CardTitle>
        <CardDescription>
          Folio gathers the derived values, facts and events that matter for the question, and the answer model replies
          from those alone. Every answer shows what it used. Needs a model key.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-4">
        <form onSubmit={ask} className="flex flex-col gap-3">
          <Input
            value={q}
            onChange={(e) => setQ(e.target.value)}
            placeholder={examples[0] ?? "Does RES-1 still get free breakfast?"}
            aria-label="Question"
          />
          {examples.length > 0 && (
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-xs text-muted-foreground">Try</span>
              {examples.map((x) => (
                <Button key={x} type="button" variant="outline" size="xs" onClick={() => setQ(x)}>
                  {x}
                </Button>
              ))}
            </div>
          )}
          <div className="flex flex-wrap items-center gap-4">
            <label className="flex items-center gap-2 text-sm" title="Turn off to compare with plain retrieval over facts and events">
              <Switch checked={useDerived} onCheckedChange={setUseDerived} /> Use derived values
            </label>
            <label className="flex items-center gap-2 text-sm text-muted-foreground">
              Answer as of
              <Input type="datetime-local" value={asOf} onChange={(e) => setAsOf(e.target.value)} className="w-auto" />
            </label>
            <Button type="submit" className="ml-auto" disabled={!q.trim() || job?.status === "running"}>
              Ask
            </Button>
          </div>
        </form>
        <JobStatus job={job} />
        {history.map((r, i) => (
          <Answer key={i} r={r} />
        ))}
      </CardContent>
    </Card>
  );
}

function FactsCard({ session }: { session: string }) {
  const { data, reload } = useResource<Fact[]>(`/v1/sessions/${enc(session)}/facts`);
  const [filter, setFilter] = useState("");
  useLiveRefresh(reload, ["facts", "ingested", "reset"], session, 1000);
  const shown = (data ?? []).filter((f) =>
    !filter || `${f.subject} ${f.predicate} ${f.object ?? ""}`.toLowerCase().includes(filter.toLowerCase()),
  );
  return (
    <Card>
      <CardHeader>
        <CardTitle>What Folio knows</CardTitle>
        <CardDescription>
          Each fact is a subject, a predicate and a value, extracted from one event. When a later event changes a fact,
          the old one is kept but marked superseded (greyed), so past answers stay explainable.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
        <Input value={filter} onChange={(e) => setFilter(e.target.value)} placeholder="Filter by subject, predicate or value" className="max-w-sm" />
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Subject</TableHead>
              <TableHead>Predicate</TableHead>
              <TableHead>Value</TableHead>
              <TableHead>State</TableHead>
              <TableHead>Since</TableHead>
              <TableHead>From event</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {shown.slice(0, 300).map((f) => (
              <TableRow key={f.id} className={f.active === false ? "text-muted-foreground" : ""}>
                <TableCell className="font-medium">{f.subject}</TableCell>
                <TableCell>{f.predicate.replaceAll("_", " ")}</TableCell>
                <TableCell>{f.object ?? f.value_num ?? "—"}</TableCell>
                <TableCell>
                  {f.negated ? (
                    <Badge variant="destructive">retraction</Badge>
                  ) : f.active === false ? (
                    <Badge variant="outline">superseded</Badge>
                  ) : (
                    <Badge variant="secondary">current</Badge>
                  )}
                </TableCell>
                <TableCell className="whitespace-nowrap text-xs">{short(f.valid_from)}</TableCell>
                <TableCell className="max-w-xs truncate text-xs text-muted-foreground" title={f.event_text ?? undefined}>
                  {f.event_text ?? f.event ?? "added by hand"}
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
        {data && data.length === 0 && (
          <p className="text-sm text-muted-foreground">
            No facts in this session. Facts come from events; agent-only sessions read documents instead. Open the demo
            session to see the facts taken from its booking events, or add events in the next tab.
          </p>
        )}
      </CardContent>
    </Card>
  );
}

type DemoInfo = { session: string | null; last_report: { questions: QResult[]; correct: number } | null };

const GENERIC_EXAMPLES = ["How many rooms does RES-1 hold now?", "Does RES-1 get free breakfast?"];

const TABS = ["ask", "facts", "ingest"] as const;

export function MemorySection({ session }: { session: string }) {
  const [tab, setTab] = useUrlTab(TABS, "ask");
  const demo = useResource<DemoInfo>("/v1/demo");
  const report = demo.data?.session === session ? demo.data.last_report : null;
  return (
    <Tabs value={tab} onValueChange={(v) => setTab(String(v))} className="flex flex-col gap-6">
      <TabsList>
        <TabsTrigger value="ask">Ask a question</TabsTrigger>
        <TabsTrigger value="facts">What Folio knows</TabsTrigger>
        <TabsTrigger value="ingest">Add events</TabsTrigger>
      </TabsList>
      <TabsContent value="ask" className="flex flex-col gap-6">
        <AskCard
          session={session}
          examples={report ? report.questions.slice(0, 4).map((x) => x.question) : GENERIC_EXAMPLES}
        />
        {report && <DemoAnswers questions={report.questions} correct={report.correct} />}
      </TabsContent>
      <TabsContent value="facts">
        <FactsCard session={session} />
      </TabsContent>
      <TabsContent value="ingest">
        <IngestCard session={session} />
      </TabsContent>
    </Tabs>
  );
}
