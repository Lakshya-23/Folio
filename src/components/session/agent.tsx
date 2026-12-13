"use client";

import { useState } from "react";
import { toast } from "sonner";
import { RiPlayLine, RiPulseLine, RiRestartLine, RiStopLine, RiUploadLine } from "@remixicon/react";

import { useLive, useLiveEvents, useLiveRefresh } from "@/components/live";
import { TurnHistory } from "@/components/session/context";
import { ContextChart, RunResults } from "@/components/session/run-results";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Field, FieldDescription, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import { useUrlTab } from "@/hooks/use-url-tab";
import { type LiveEvent, enc, post, useResource } from "@/lib/api";
import { fmtValue } from "@/lib/folio";

const STRATEGIES = [
  { id: "auto", label: "Auto (UCB1)", help: "Folio picks the strategy with the best record for this model, trying each one first." },
  { id: "isolate", label: "Isolate", help: "One sub-agent per subgoal, each with a fresh context; they share the graph." },
  { id: "compile", label: "Compile", help: "One agent; its prompt is rebuilt from the graph every turn." },
  { id: "compile_summary", label: "Compile + summary", help: "Like Compile, plus a rolling summary of older turns." },
];

type Corpus = { path: string; docs: number };
type Subgoal = { id: string | null; text: string; status: string; result: string | null; agent: string | null };
type Info = { plan: { goal: string; subgoals: Subgoal[] } | null; strategy: { choice: string; reason: string } | null };
type AgentRow = { agent: string; turns: number; tokens: number; nodes: { id: string; label: string; rel: string }[] };
type Stat = { name: string; runs: number; successes: number; mean_reward: number };
type Strategies = { model: string; current: Stat[] };

function line(e: LiveEvent): { tone: "default" | "warn" | "good" | "muted"; label: string; text: string } | null {
  const d = e.data as Record<string, unknown>;
  const s = (k: string) => String(d[k] ?? "");
  switch (e.kind) {
    case "plan":
      return { tone: "default", label: "plan", text: `${(d.subgoals as unknown[])?.length ?? 0} subgoals` };
    case "strategy":
      return { tone: "default", label: "strategy", text: `${s("strategy")}: ${s("reason")}` };
    case "subagent_start":
      return { tone: "default", label: "sub-agent", text: `started on “${s("text")}”` };
    case "subagent_done":
      return { tone: s("status") === "done" ? "good" : "warn", label: "sub-agent", text: `${s("status")} after ${s("turns")} turns: ${s("summary")}` };
    case "turn":
      return { tone: "muted", label: "turn", text: `${s("index")} (${s("agent") === "orchestrator" ? "orchestrator" : "sub-agent"}), context ${s("tokens_used")} tokens` };
    case "tool":
      return { tone: "muted", label: s("name"), text: s("result").split("\n")[0] };
    case "fold":
      return { tone: "default", label: "filed", text: `${s("tokens_before")} tokens as ${s("artifact")}` };
    case "read_skipped":
      return { tone: "default", label: "read once", text: `${s("doc")} was already read; reused what was filed` };
    case "recall":
      return { tone: "muted", label: "recall", text: `${(d.items as unknown[])?.length ?? 0} items${d.proactive ? " (proactive)" : ""}` };
    case "giveup":
      return { tone: "warn", label: "give-up", text: `caught by the ${s("source")}${d.reason ? `: ${s("reason")}` : ""}. Frontier added to the next prompt.` };
    case "verify":
      return d.ok
        ? { tone: "good", label: "verify", text: "answer verified: every cited claim has quoted evidence" }
        : { tone: "warn", label: "verify", text: `rejected: ${(d.issues as string[])?.join("; ")}` };
    case "derived":
      return { tone: "default", label: "derived", text: `${((d.changed as string[]) ?? []).join(", ")}` };
    case "verdict":
      return d.verified
        ? { tone: "good", label: "done", text: fmtValue(d.answer) }
        : { tone: "warn", label: "stopped", text: s("abstained") };
    case "resume":
      return { tone: "default", label: "resume", text: `from turn ${s("from_turn")}` };
    case "stopped":
      return { tone: "warn", label: "stopped", text: "run stopped by you" };
    default:
      return null;
  }
}

const TABS = ["run", "results", "context"] as const;

const TONE: Record<string, string> = {
  default: "",
  muted: "text-muted-foreground",
  warn: "text-destructive",
  good: "text-primary",
};

export function AgentSection({ session }: { session: string }) {
  const { jobs } = useLive();
  const running = jobs.find((j) => j.kind === "agent" && j.session === session && j.status === "running");
  const corpora = useResource<Corpus[]>("/v1/corpora");
  const info = useResource<Info>(`/v1/sessions/${enc(session)}`);
  const agents = useResource<AgentRow[]>(`/v1/sessions/${enc(session)}/agents`);
  const stats = useResource<Strategies>("/v1/strategies");
  const [task, setTask] = useState("");
  const [strategy, setStrategy] = useState("auto");
  const [turns, setTurns] = useState("30");
  const [corpus, setCorpus] = useState("none");
  const [events, setEvents] = useState<LiveEvent[]>([]);
  const [tab, setTab] = useUrlTab(TABS, "run");

  useLiveEvents(
    (e) => setEvents((prev) => [...prev.slice(-400), e]),
    ["plan", "strategy", "subagent_start", "subagent_done", "turn", "tool", "fold", "read_skipped", "recall", "giveup", "verify", "derived", "verdict", "resume", "stopped"],
    session,
  );
  useLiveRefresh(
    () => (info.reload(), agents.reload(), stats.reload()),
    ["plan", "subagent_start", "subagent_done", "verdict", "strategy"],
    session,
    600,
  );

  async function start(e: React.FormEvent) {
    e.preventDefault();
    try {
      setEvents([]);
      await post(`/v1/sessions/${enc(session)}/run`, {
        task,
        strategy,
        max_turns: Number(turns) || undefined,
        corpus: corpus === "none" ? undefined : corpus,
      });
      toast.message("Agent started");
    } catch (err) {
      toast.error((err as Error).message);
    }
  }
  async function act(path: string, body?: unknown) {
    try {
      await post(`/v1/sessions/${enc(session)}/${path}`, body);
    } catch (err) {
      toast.error((err as Error).message);
    }
  }
  async function upload(files: FileList | null) {
    if (!files?.length) return;
    const list = await Promise.all([...files].map(async (f) => ({ name: f.name, text: await f.text() })));
    try {
      await post(`/v1/sessions/${enc(session)}/corpus`, { files: list });
      toast.message(`Loading ${list.length} documents`);
      setTimeout(corpora.reload, 1500);
    } catch (err) {
      toast.error((err as Error).message);
    }
  }
  const strat = STRATEGIES.find((s) => s.id === strategy)!;
  const subs = info.data?.plan?.subgoals.filter((s) => s.id) ?? [];

  return (
    <Tabs value={tab} onValueChange={(v) => setTab(String(v))} className="flex flex-col gap-6">
      <TabsList>
        <TabsTrigger value="run">Run a task</TabsTrigger>
        <TabsTrigger value="results">Last run</TabsTrigger>
        <TabsTrigger value="context">Prompt per turn</TabsTrigger>
      </TabsList>
      <TabsContent value="run" className="flex flex-col gap-6">
        <div className="grid gap-6 lg:grid-cols-2">
          <Card>
            <CardHeader>
              <CardTitle>Run a task</CardTitle>
              <CardDescription>
                The agent splits the task into subgoals, reads the documents, and records claims with quoted evidence.
                It may only finish when a verifier finds evidence for every claim it cites. Needs a model key; to see a
                finished run without one, open Last run.
              </CardDescription>
            </CardHeader>
            <CardContent>
              <form onSubmit={start}>
                <FieldGroup>
                  <Field>
                    <FieldLabel htmlFor="task">Task</FieldLabel>
                    <Textarea
                      id="task"
                      value={task}
                      onChange={(e) => setTask(e.target.value)}
                      className="min-h-28"
                      placeholder="Prepare the final offsite plan and flag every policy issue, citing the documents."
                    />
                  </Field>
                  <div className="grid gap-4 sm:grid-cols-2">
                    <Field>
                      <FieldLabel>Strategy</FieldLabel>
                      <Select value={strategy} onValueChange={(v) => setStrategy(String(v))}>
                        <SelectTrigger className="w-full">
                          <SelectValue>{strat.label}</SelectValue>
                        </SelectTrigger>
                        <SelectContent>
                          {STRATEGIES.map((s) => (
                            <SelectItem key={s.id} value={s.id}>
                              {s.label}
                            </SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                      <FieldDescription>{strat.help}</FieldDescription>
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="turns">Turn budget</FieldLabel>
                      <Input id="turns" type="number" min={1} max={200} value={turns} onChange={(e) => setTurns(e.target.value)} />
                      <FieldDescription>For the whole run, sub-agents included.</FieldDescription>
                    </Field>
                  </div>
                  <Field>
                    <FieldLabel>Documents</FieldLabel>
                    <div className="flex flex-wrap items-center gap-2">
                      <Select value={corpus} onValueChange={(v) => setCorpus(String(v))}>
                        <SelectTrigger className="min-w-56">
                          <SelectValue>{corpus === "none" ? "Already in this session" : corpus}</SelectValue>
                        </SelectTrigger>
                        <SelectContent>
                          <SelectItem value="none">Already in this session</SelectItem>
                          {(corpora.data ?? []).map((c) => (
                            <SelectItem key={c.path} value={c.path}>
                              {c.path} ({c.docs})
                            </SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                      <label className="inline-flex cursor-pointer items-center gap-1.5 text-sm underline underline-offset-4">
                        <RiUploadLine className="size-4" /> Upload .md or .txt files
                        <input type="file" multiple accept=".md,.txt" className="sr-only" onChange={(e) => upload(e.target.files)} />
                      </label>
                    </div>
                  </Field>
                  <div className="flex flex-wrap gap-2">
                    <Button type="submit" disabled={!!running || !task.trim()}>
                      <RiPlayLine data-icon="inline-start" /> Start run
                    </Button>
                    <Button type="button" variant="outline" disabled={!running} onClick={() => act("stop")}>
                      <RiStopLine data-icon="inline-start" /> Stop
                    </Button>
                    <Button
                      type="button"
                      variant="outline"
                      disabled={!!running || !info.data?.plan}
                      onClick={() => act("resume", { strategy: "auto", max_turns: Number(turns) || undefined })}
                    >
                      <RiRestartLine data-icon="inline-start" /> Resume
                    </Button>
                  </div>
                </FieldGroup>
              </form>
            </CardContent>
          </Card>

          <Card className="min-h-96">
            <CardHeader>
              <CardTitle>Live activity</CardTitle>
              <CardDescription>
                {running
                  ? "Running now: plans, tool calls, documents filed out of the prompt, recalls and checks, as they happen."
                  : "Each step of a run shows here as it happens: plans, tool calls, filing, recalls and checks."}
              </CardDescription>
            </CardHeader>
            <CardContent className="relative flex-1">
              {events.length === 0 ? (
                <div className="flex h-full flex-col items-center justify-center gap-2 rounded-xl border border-dashed p-6 text-center text-sm text-muted-foreground">
                  <RiPulseLine className="size-6" />
                  Nothing is running. Start a run to watch it here.
                </div>
              ) : (
                <ScrollArea className="absolute inset-x-6 inset-y-0 pr-3">
                  <ol className="flex flex-col gap-1.5">
                    {events.map((e, i) => {
                      const l = line(e);
                      if (!l) return null;
                      return (
                        <li key={i} className={`grid grid-cols-[4.5rem_6rem_1fr] gap-2 text-sm ${TONE[l.tone]}`}>
                          <span className="font-mono text-xs leading-5 text-muted-foreground">{e.at.slice(11, 19)}</span>
                          <span className="truncate text-xs leading-5 font-medium">{l.label}</span>
                          <span className="break-words leading-5">{l.text}</span>
                        </li>
                      );
                    })}
                  </ol>
                </ScrollArea>
              )}
            </CardContent>
          </Card>
        </div>
        {subs.length > 0 && (
          <Card>
            <CardHeader>
              <CardTitle>Plan and sub-agents</CardTitle>
              <CardDescription>{info.data?.plan?.goal}</CardDescription>
            </CardHeader>
            <CardContent className="grid gap-3 md:grid-cols-2">
              {subs.map((s) => {
                const a = agents.data?.find((x) => x.agent === s.id);
                return (
                  <div key={s.id} className="flex flex-col gap-1 rounded-xl border p-3">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-sm font-medium">{s.text}</span>
                      <Badge variant={s.status === "done" ? "default" : s.status === "failed" ? "destructive" : "outline"}>{s.status}</Badge>
                    </div>
                    {a && (
                      <span className="text-xs text-muted-foreground">
                        sub-agent: {a.turns} turns, {a.tokens.toLocaleString()} tokens, read or produced {a.nodes.length} nodes
                      </span>
                    )}
                    {s.result && <p className="text-sm text-muted-foreground">{s.result}</p>}
                  </div>
                );
              })}
            </CardContent>
          </Card>
        )}
      </TabsContent>
      <TabsContent value="results">
        <RunResults
          session={session}
          aside={
            <Card>
              <CardHeader>
                <CardTitle>Strategy record (UCB1)</CardTitle>
                <CardDescription>
                  {info.data?.strategy ? `This session: ${info.data.strategy.reason}` : `Stats for ${stats.data?.model ?? "the orchestrator model"}.`}
                </CardDescription>
              </CardHeader>
              <CardContent>
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Strategy</TableHead>
                      <TableHead className="text-right">Runs</TableHead>
                      <TableHead className="text-right">Verified</TableHead>
                      <TableHead className="text-right">Mean reward</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {(stats.data?.current ?? []).map((s) => (
                      <TableRow key={s.name}>
                        <TableCell className="font-medium">{s.name}</TableCell>
                        <TableCell className="text-right tabular-nums">{s.runs}</TableCell>
                        <TableCell className="text-right tabular-nums">{s.successes}</TableCell>
                        <TableCell className="text-right tabular-nums">{s.mean_reward.toFixed(3)}</TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </CardContent>
            </Card>
          }
        />
      </TabsContent>
      <TabsContent value="context" className="flex flex-col gap-6">
        <ContextChart session={session} />
        <TurnHistory session={session} />
      </TabsContent>
    </Tabs>
  );
}
