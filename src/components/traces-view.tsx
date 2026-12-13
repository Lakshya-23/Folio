"use client";

import { useMemo, useState } from "react";
import { RiRefreshLine, RiUploadLine } from "@remixicon/react";

import { useLiveRefresh } from "@/components/live";
import { Switch } from "@/components/ui/switch";

import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty, EmptyDescription, EmptyHeader, EmptyTitle } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { useResource } from "@/lib/api";

type Span = {
  trace_id: string;
  span_id: string;
  parent_span_id: string | null;
  name: string;
  start_ms: number;
  duration_ms: number;
  status: string;
  attributes: Record<string, unknown>;
};

type TraceSummary = { id: string; root: Span; spans: Span[]; start: number; end: number };

const HIDDEN_ATTRS = new Set(["code.file.path", "code.module.name", "code.line.number", "thread.id", "thread.name", "target", "busy_ns", "idle_ns"]);

function parse(text: string): Span[] {
  const out: Span[] = [];
  for (const line of text.split("\n")) {
    if (!line.trim()) continue;
    try {
      out.push(JSON.parse(line) as Span);
    } catch {
      /* skip partial lines */
    }
  }
  return out;
}

function group(spans: Span[]): TraceSummary[] {
  const by = new Map<string, Span[]>();
  for (const s of spans) by.set(s.trace_id, [...(by.get(s.trace_id) ?? []), s]);
  const out: TraceSummary[] = [];
  for (const [id, list] of by) {
    const ids = new Set(list.map((s) => s.span_id));
    const root = list.find((s) => !s.parent_span_id || !ids.has(s.parent_span_id)) ?? list[0];
    const start = Math.min(...list.map((s) => s.start_ms));
    const end = Math.max(...list.map((s) => s.start_ms + s.duration_ms));
    out.push({ id, root, spans: list, start, end });
  }
  return out.sort((a, b) => b.start - a.start);
}

/** Depth-first order with depth, for the waterfall. */
function ordered(t: TraceSummary): { span: Span; depth: number }[] {
  const kids = new Map<string, Span[]>();
  for (const s of t.spans) if (s.parent_span_id) kids.set(s.parent_span_id, [...(kids.get(s.parent_span_id) ?? []), s]);
  const ids = new Set(t.spans.map((s) => s.span_id));
  const roots = t.spans.filter((s) => !s.parent_span_id || !ids.has(s.parent_span_id));
  const out: { span: Span; depth: number }[] = [];
  const walk = (s: Span, d: number) => {
    out.push({ span: s, depth: d });
    for (const c of (kids.get(s.span_id) ?? []).sort((a, b) => a.start_ms - b.start_ms)) walk(c, d + 1);
  };
  roots.sort((a, b) => a.start_ms - b.start_ms).forEach((r) => walk(r, 0));
  return out;
}

const fmtMs = (ms: number) => (ms >= 1000 ? `${(ms / 1000).toFixed(2)} s` : `${ms.toFixed(1)} ms`);

const attr = (s: Span, ...keys: string[]) => {
  for (const k of keys) if (s.attributes[k] !== undefined && s.attributes[k] !== null) return String(s.attributes[k]);
  return "";
};

export function TracesView() {
  const [loaded, setLoaded] = useState<Span[] | null>(null);
  const [filter, setFilter] = useState("");
  const [session, setSession] = useState("");
  const [model, setModel] = useState("");
  const [follow, setFollow] = useState(true);
  const [selected, setSelected] = useState<string | null>(null);
  const remote = useResource<unknown>("/v1/traces?limit=5000");
  const status = useResource<{ tracing: { langsmith: string | null; project: string } }>("/v1/status");
  const error = remote.error ?? null;
  // A single-span file parses as one JSON object; anything longer stays text (JSONL).
  const text = remote.data === undefined ? null : typeof remote.data === "string" ? remote.data : JSON.stringify(remote.data);
  const fromServer = () => {
    setLoaded(null);
    remote.reload();
  };
  useLiveRefresh(() => follow && !loaded && remote.reload(), ["turn", "verdict", "job", "derived", "ingested"], undefined, 2500);

  const spans = useMemo(() => loaded ?? (typeof text === "string" ? parse(text) : []), [loaded, text]);
  const traces = useMemo(() => group(spans), [spans]);
  const sessions = useMemo(() => [...new Set(spans.map((s) => attr(s, "folio.session", "session")).filter(Boolean))].sort(), [spans]);
  const models = useMemo(() => [...new Set(spans.map((s) => attr(s, "gen_ai.request.model")).filter(Boolean))].sort(), [spans]);
  const visible = traces.filter(
    (t) =>
      (!filter || t.spans.some((s) => s.name.includes(filter))) &&
      (!session || t.spans.some((s) => attr(s, "folio.session", "session") === session)) &&
      (!model || t.spans.some((s) => attr(s, "gen_ai.request.model") === model)),
  );
  const current = traces.find((t) => t.id === selected) ?? visible[0];
  const rows = current ? ordered(current) : [];
  const total = current ? Math.max(1, current.end - current.start) : 1;
  const tokens = (current?.spans ?? []).reduce(
    (a, s) => [a[0] + Number(s.attributes["gen_ai.usage.input_tokens"] ?? 0), a[1] + Number(s.attributes["gen_ai.usage.output_tokens"] ?? 0)],
    [0, 0],
  );
  const llmCalls = (current?.spans ?? []).filter((s) => s.name === "chat").length;

  return (
    <div className="flex flex-col gap-4">
      <Card>
        <CardContent className="flex flex-wrap items-center gap-3">
          <Button variant="outline" onClick={fromServer}>
            <RiRefreshLine data-icon="inline-start" /> Refresh
          </Button>
          <label className="flex items-center gap-2 text-sm">
            <Switch checked={follow} onCheckedChange={setFollow} /> Follow new spans
          </label>
          <Button variant="ghost" render={<label />} nativeButton={false}>
            <RiUploadLine data-icon="inline-start" /> Open a trace file
            <input
              type="file"
              accept=".jsonl,.json,.txt"
              className="hidden"
              onChange={async (e) => {
                const f = e.target.files?.[0];
                if (f) setLoaded(parse(await f.text()));
              }}
            />
          </Button>
          <div className="ml-auto flex flex-wrap gap-2">
            <Input className="w-52" placeholder="Span name, e.g. folio.recall" value={filter} onChange={(e) => setFilter(e.target.value)} />
            <select className="h-9 rounded-3xl border bg-input/50 px-3 text-sm" value={session} onChange={(e) => setSession(e.target.value)} aria-label="Session">
              <option value="">All sessions</option>
              {sessions.map((x) => (
                <option key={x}>{x}</option>
              ))}
            </select>
            <select className="h-9 rounded-3xl border bg-input/50 px-3 text-sm" value={model} onChange={(e) => setModel(e.target.value)} aria-label="Model">
              <option value="">All models</option>
              {models.map((x) => (
                <option key={x}>{x}</option>
              ))}
            </select>
          </div>
        </CardContent>
      </Card>
      {status.data?.tracing.langsmith ? (
        <p className="text-sm text-muted-foreground">
          The same spans go to LangSmith, project {status.data.tracing.project}:{" "}
          <a className="underline underline-offset-4" href="https://smith.langchain.com" target="_blank" rel="noreferrer">
            open LangSmith
          </a>
          .
        </p>
      ) : (
        <p className="text-sm text-muted-foreground">
          LangSmith is off. Set LANGSMITH_API_KEY in .env and restart to send these spans there too.
        </p>
      )}
      {error && (
        <Alert variant="destructive">
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}
      {traces.length === 0 ? (
        <Empty className="border">
          <EmptyHeader>
            <EmptyTitle>No spans loaded</EmptyTitle>
            <EmptyDescription>Run the demo or ask a question to see spans.</EmptyDescription>
          </EmptyHeader>
        </Empty>
      ) : (
        <div className="grid gap-4 lg:grid-cols-[22rem_1fr]">
          <Card>
            <CardHeader>
              <CardTitle>Traces</CardTitle>
              <CardDescription>
                {visible.length} traces, {spans.length} spans
              </CardDescription>
            </CardHeader>
            <CardContent>
              <ScrollArea className="h-[36rem] pr-3">
                <div className="flex flex-col gap-1">
                  {visible.map((t) => (
                    <Button
                      key={t.id}
                      variant={current?.id === t.id ? "secondary" : "ghost"}
                      className="h-auto justify-between py-2"
                      onClick={() => setSelected(t.id)}
                    >
                      <span className="truncate">{t.root.name}</span>
                      <span className="text-xs text-muted-foreground">
                        {t.spans.length} spans, {fmtMs(t.end - t.start)}
                      </span>
                    </Button>
                  ))}
                </div>
              </ScrollArea>
            </CardContent>
          </Card>
          <Card>
            <CardHeader>
              <CardTitle>{current?.root.name}</CardTitle>
              <CardDescription>
                {current ? `${fmtMs(current.end - current.start)}, ${llmCalls} model call${llmCalls === 1 ? "" : "s"}, ${tokens[0].toLocaleString()} tokens in, ${tokens[1].toLocaleString()} out` : ""}
              </CardDescription>
            </CardHeader>
            <CardContent>
              <ScrollArea className="h-[36rem]">
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Span</TableHead>
                      <TableHead className="w-1/3">Timeline</TableHead>
                      <TableHead className="text-right">Duration</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {rows.map(({ span, depth }) => {
                      const attrs = Object.entries(span.attributes).filter(([k]) => !HIDDEN_ATTRS.has(k));
                      return (
                        <TableRow key={span.span_id}>
                          <TableCell style={{ paddingLeft: `${depth * 1.25 + 0.5}rem` }} className="align-top">
                            <div className="flex flex-col gap-1">
                              <span className="font-medium">{span.name}</span>
                              <div className="flex flex-wrap gap-1">
                                {attrs.slice(0, 8).map(([k, v]) => (
                                  <Badge key={k} variant="outline" className="font-mono text-[10px]">
                                    {k}={String(v).slice(0, 40)}
                                  </Badge>
                                ))}
                              </div>
                            </div>
                          </TableCell>
                          <TableCell className="align-top">
                            <div className="relative h-2 rounded-full bg-muted">
                              <div
                                className="absolute h-2 rounded-full bg-primary"
                                style={{
                                  left: `${(100 * (span.start_ms - current!.start)) / total}%`,
                                  width: `${Math.max(0.5, (100 * span.duration_ms) / total)}%`,
                                }}
                              />
                            </div>
                          </TableCell>
                          <TableCell className="text-right align-top font-mono">{fmtMs(span.duration_ms)}</TableCell>
                        </TableRow>
                      );
                    })}
                  </TableBody>
                </Table>
              </ScrollArea>
            </CardContent>
          </Card>
        </div>
      )}
    </div>
  );
}
