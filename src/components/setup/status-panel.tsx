"use client";

import Link from "next/link";
import { useState } from "react";
import { toast } from "sonner";
import { RiPlayLine, RiRefreshLine } from "@remixicon/react";

import { DemoAnswers, type QResult, Yes } from "@/components/demo-answers";
import { useLive, useLiveEvents } from "@/components/live";
import { PageHeader } from "@/components/page-header";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button, buttonVariants } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { enc, post, useResource } from "@/lib/api";

type Key = { provider: string; name: string; env_var: string | null; present: boolean; source: string | null; used_by: string[] };
type Model = { role: string; model: string | null; provider?: string; key_env?: string | null; key_present?: boolean; error?: string };
type Status = {
  version: string;
  unset_roles: string[];
  env_file: string;
  env_file_exists: boolean;
  live_ready: boolean;
  missing_keys: string[];
  keys: Key[];
  models: Model[];
  replay: { mode: string; local: { dir: string; entries: number }; demo: { dir: string; entries: number } };
  store: { path: string; seed: string; seed_exists: boolean; nodes: number; relationships: number; bytes: number; by_label: { label: string; n: number }[]; migrations: number[] };
  embeddings: { model: string; dims: number; cache_dir: string; downloaded: boolean };
  tracing: { trace_file: string | null; langsmith: string | null; warning: string | null; langsmith_key_present: boolean; project: string };
  rate_limit: { requests_per_minute: number; per_model?: Record<string, number>; requests_per_day: number; max_retries: number; backoff_initial_ms: number; backoff_max_ms: number };
  restart_required: string[];
  jobs_running: number;
};
type Demo = {
  recorded: boolean;
  replay_entries: number;
  session: string | null;
  questions: number | null;
  running_job: string | null;
  last_report: { questions: QResult[]; correct: number; replay_hits: number; replay_misses: number; run: { verified: boolean; turns: number; strategy: string } | null } | null;
};

function Row({ k, v }: { k: string; v: React.ReactNode }) {
  return (
    <div className="flex items-baseline justify-between gap-4 py-1.5 text-sm">
      <span className="text-muted-foreground">{k}</span>
      <span className="min-w-0 truncate text-right">{v}</span>
    </div>
  );
}

const kb = (b: number) => (b > 1e6 ? `${(b / 1e6).toFixed(1)} MB` : `${Math.round(b / 1e3)} KB`);

export function StatusPanel() {
  const status = useResource<Status>("/v1/status");
  const demo = useResource<Demo>("/v1/demo");
  const { rate } = useLive();
  const [reloading, setReloading] = useState(false);
  useLiveEvents(() => (status.reload(), demo.reload()), ["config", "job"]);
  const s = status.data;

  async function reloadEnv() {
    setReloading(true);
    try {
      const r = await post<{ entries: number; env_file_exists: boolean }>("/v1/env/reload");
      toast.success(r.env_file_exists ? `.env reloaded (${r.entries} entries)` : "No .env file found");
      status.reload();
    } catch (e) {
      toast.error((e as Error).message);
    } finally {
      setReloading(false);
    }
  }

  async function runDemo() {
    try {
      await post("/v1/demo");
      toast.message("Demo started. Follow it in Jobs.");
      demo.reload();
    } catch (e) {
      toast.error((e as Error).message);
    }
  }

  const providers = s?.keys ?? [];

  return (
    <>
      <PageHeader level={2} title="Status" description="What is set up right now.">
        <Button variant="outline" onClick={reloadEnv} disabled={reloading}>
          <RiRefreshLine data-icon="inline-start" /> Reload .env
        </Button>
      </PageHeader>

      {s && s.unset_roles.length > 0 && (
        <Alert>
          <AlertTitle>No model chosen for {s.unset_roles.join(", ")}</AlertTitle>
          <AlertDescription>
            Pick a provider and model for these roles in <Link className="underline underline-offset-4" href="/setup?tab=settings">Models and limits</Link>.
          </AlertDescription>
        </Alert>
      )}
      {s && !s.live_ready && s.missing_keys.length > 0 && (
        <Alert>
          <AlertTitle>Live runs need {s.missing_keys.join(", ")}</AlertTitle>
          <AlertDescription>
            Open <code>{s.env_file}</code> at the project root{s.env_file_exists ? "" : " (it does not exist yet)"}, set{" "}
            <code>{s.missing_keys[0]}=your-key</code>, save, then press Reload .env. The demo below works without a key.
          </AlertDescription>
        </Alert>
      )}
      {s && s.restart_required.length > 0 && (
        <Alert variant="destructive">
          <AlertTitle>Restart required</AlertTitle>
          <AlertDescription>
            Saved changes to {s.restart_required.join(", ")} apply after restarting <code>npm run dev</code>.
          </AlertDescription>
        </Alert>
      )}

      <div className="grid gap-6 lg:grid-cols-[1.4fr_1fr]">
        <Card>
          <CardHeader>
            <CardTitle>API keys</CardTitle>
            <CardDescription>
              Keys live only in the <code>.env</code> file at the project root. This page shows whether each one is
              found, never its value. The demo needs none.
            </CardDescription>
          </CardHeader>
          <CardContent>
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Provider</TableHead>
                  <TableHead>Variable</TableHead>
                  <TableHead>Key</TableHead>
                  <TableHead>Used by</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {providers.map((k) => (
                  <TableRow key={k.provider}>
                    <TableCell className="font-medium">{k.name}</TableCell>
                    <TableCell className="font-mono text-xs">{k.env_var}</TableCell>
                    <TableCell>
                      <Yes ok={k.present} yes={`detected${k.source === "environment" ? " (shell)" : ""}`} no="missing" />
                    </TableCell>
                    <TableCell className="min-w-40 text-xs whitespace-normal text-muted-foreground">
                      {k.used_by.length ? k.used_by.join(", ") : k.provider === "langsmith" ? "tracing" : "not used"}
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
            <p className="mt-3 text-xs text-muted-foreground">
              Folio supports Google Gemini, OpenAI and Anthropic. Choose the model for each role under Models and limits; only the
              keys of providers you use are needed.
            </p>
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle>Demo</CardTitle>
            <CardDescription>Replays recorded model calls, so it runs without a key.</CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-3">
            <Row k="Recorded calls" v={demo.data ? demo.data.replay_entries : "…"} />
            {demo.data?.last_report && (
              <Row
                k="Last run"
                v={`${demo.data.last_report.correct} of ${demo.data.last_report.questions.length} answers correct${demo.data.last_report.run ? `, agent ${demo.data.last_report.run.verified ? "verified" : "unverified"} (${demo.data.last_report.run.strategy})` : ""}`}
              />
            )}
            <div className="flex flex-wrap gap-2">
              <Button onClick={runDemo} disabled={!demo.data?.recorded || !!demo.data?.running_job}>
                <RiPlayLine data-icon="inline-start" /> {demo.data?.running_job ? "Demo running…" : "Run demo"}
              </Button>
              {demo.data?.session && (
                <Link className={buttonVariants({ variant: "outline" })} href={`/s/${enc(demo.data.session)}/graph`}>
                  Open the demo session
                </Link>
              )}
            </div>
            {demo.data && !demo.data.recorded && (
              <p className="text-xs text-muted-foreground">Not recorded on this copy yet: demo/replay is empty.</p>
            )}
          </CardContent>
        </Card>
      </div>

      {demo.data?.last_report && (
        <DemoAnswers questions={demo.data.last_report.questions} correct={demo.data.last_report.correct} />
      )}

      <div className="grid gap-6 md:grid-cols-2 xl:grid-cols-3">
        <Card>
          <CardHeader>
            <CardTitle>Models</CardTitle>
            <CardDescription>One model per job (role). Change them under Models and limits.</CardDescription>
          </CardHeader>
          <CardContent>
            {s?.models.map((m) => (
              <Row
                key={m.role}
                k={m.role}
                v={
                  <span className="inline-flex items-center gap-2">
                    <span className="font-mono text-xs">{m.model ?? "not set"}</span>
                    {m.key_present === false && <Badge variant="outline">no key</Badge>}
                  </span>
                }
              />
            ))}
            <Row k="Replay cache" v={`${s?.replay.mode ?? "…"}, ${s?.replay.local.entries ?? 0} local entries`} />
          </CardContent>
        </Card>
        <Card>
          <CardHeader>
            <CardTitle>Store</CardTitle>
            <CardDescription>A single Relate file. Website actions write to the working copy.</CardDescription>
          </CardHeader>
          <CardContent>
            <Row k="Working store" v={<span className="font-mono text-xs">{s?.store.path}</span>} />
            <Row k="Committed store" v={<span className="font-mono text-xs">{s?.store.seed}{s && !s.store.seed_exists ? " (not built yet)" : ""}</span>} />
            <Row k="Nodes" v={s?.store.nodes.toLocaleString()} />
            <Row k="Relationships" v={s?.store.relationships.toLocaleString()} />
            <Row k="Size" v={s ? kb(s.store.bytes) : ""} />
            <Row k="Embeddings" v={s ? `${s.embeddings.model} (${s.embeddings.downloaded ? "ready" : "downloads on first use"})` : ""} />
          </CardContent>
        </Card>
        <Card>
          <CardHeader>
            <CardTitle>Tracing and rate limits</CardTitle>
            <CardDescription>Spans go to a local file, and to LangSmith when its key is set.</CardDescription>
          </CardHeader>
          <CardContent>
            <Row k="Trace file" v={<span className="font-mono text-xs">{s?.tracing.trace_file ?? "off"}</span>} />
            <Row
              k="LangSmith"
              v={
                s?.tracing.langsmith
                  ? `on, project ${s.tracing.project}`
                  : s?.tracing.langsmith_key_present
                    ? "key found: restart to enable"
                    : "off"
              }
            />
            <Row k="Requests per minute" v={s?.rate_limit.requests_per_minute} />
            {Object.entries(s?.rate_limit.per_model ?? {}).map(([m, rpm]) => (
              <Row key={`rpm-${m}`} k={`Requests per minute, ${m}`} v={rpm} />
            ))}
            <Row k="Retries on 429" v={s ? `${s.rate_limit.max_retries}, backoff up to ${s.rate_limit.backoff_max_ms / 1000}s` : ""} />
            {Object.values(rate).map((r) => (
              <Row key={r.model} k={r.model} v={<Badge variant={r.state === "failed" ? "destructive" : "secondary"}>{r.state}</Badge>} />
            ))}
          </CardContent>
        </Card>
      </div>
    </>
  );
}
