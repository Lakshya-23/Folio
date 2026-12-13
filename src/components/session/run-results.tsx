"use client";

import { Bar, BarChart, CartesianGrid, ReferenceLine, XAxis, YAxis } from "recharts";

import { useLiveRefresh } from "@/components/live";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { type ChartConfig, ChartContainer, ChartTooltip, ChartTooltipContent } from "@/components/ui/chart";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { enc, useResource } from "@/lib/api";

type Subgoal = { id: string | null; text: string; status: string; order: number; result: string | null; agent: string | null; artifact: string | null };
type Run = { id: string; kind: string | null; started_at: string | null; ended_at: string | null; metrics: Record<string, unknown> | null };
type Overview = {
  session: { id: string; title?: string; status?: string; mode?: string };
  plan: { goal_id: string; goal: string; subgoals: Subgoal[] } | null;
  counts: { label: string; n: number }[];
  runs: Run[];
  strategy: { choice: string; reason: string; model: string; manual: boolean; scores: string | null } | null;
  turn_tokens: { index: number; agent: string | null; context_tokens: number | null; tokens_in: number | null; tokens_out: number | null }[];
  budget: number;
};

function Metric({ label, value }: { label: string; value: React.ReactNode }) {
  return (
    <div className="flex flex-col gap-0.5">
      <dt className="text-xs text-muted-foreground">{label}</dt>
      <dd className="text-lg font-semibold tabular-nums">{value ?? "—"}</dd>
    </div>
  );
}

function useOverview(session: string) {
  const res = useResource<Overview>(`/v1/sessions/${enc(session)}`);
  useLiveRefresh(res.reload, ["plan", "turn", "subagent_done", "verdict", "strategy"], session, 900);
  return res.data;
}

/** The last agent run's metrics, with why its strategy was chosen (and `aside`) in a column beside it. */
export function RunResults({ session, aside }: { session: string; aside?: React.ReactNode }) {
  const data = useOverview(session);
  if (!data) return null;
  const run = data.runs.find((r) => r.kind !== "demo" && r.metrics) ?? data.runs.find((r) => r.metrics) ?? null;
  const m = (run?.metrics ?? {}) as Record<string, number | string | boolean | null>;
  const scores: { name: string; runs: number; mean_reward: number; ucb: number | null }[] = (() => {
    try {
      return data.strategy?.scores ? JSON.parse(data.strategy.scores) : [];
    } catch {
      return [];
    }
  })();
  if (!run && !data.strategy) {
    return (
      <div className="flex flex-col gap-6">
        <p className="text-sm text-muted-foreground">
          No agent run has finished in this session yet. The demo session has a finished, verified run.
        </p>
        {aside}
      </div>
    );
  }
  return (
    <div className="grid items-start gap-6 lg:grid-cols-[1.4fr_1fr]">
        {run && (
          <Card>
            <CardHeader>
              <CardTitle>Last agent run</CardTitle>
              <CardDescription>
                {m.verified ? "Finished with a verified, evidence-cited answer." : String(m.abstained ?? "No verified answer.")}
              </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-4">
              {typeof m.answer === "string" && <p className="text-sm leading-relaxed">{m.answer}</p>}
              <dl className="grid grid-cols-3 gap-4">
                <Metric label="Strategy" value={String(m.strategy ?? "—")} />
                <Metric label="Turns" value={m.turns as number} />
                <Metric label="Sub-agents" value={m.subagents as number} />
                <Metric label="Peak context" value={m.peak_context_tokens as number} />
                <Metric label="Avg context" value={m.avg_context_tokens as number} />
                <Metric label="Tool calls" value={m.tool_calls as number} />
                <Metric label="Folds" value={m.folds as number} />
                <Metric label="Recalls" value={m.recalls as number} />
                <Metric label="Give-ups caught" value={m.giveups_detected as number} />
                <Metric label="Tokens in" value={(m.tokens_in as number)?.toLocaleString()} />
                <Metric label="Tokens out" value={(m.tokens_out as number)?.toLocaleString()} />
                <Metric label="Time" value={m.latency_ms ? `${Math.round(Number(m.latency_ms) / 1000)}s` : "—"} />
              </dl>
            </CardContent>
          </Card>
        )}
        <div className="flex flex-col gap-6">
          {data.strategy && (
            <Card>
              <CardHeader>
                <CardTitle>Why this strategy</CardTitle>
                <CardDescription>{data.strategy.reason}</CardDescription>
              </CardHeader>
              {scores.length > 0 && (
                <CardContent>
                  <Table>
                    <TableHeader>
                      <TableRow>
                        <TableHead>Strategy</TableHead>
                        <TableHead className="text-right">Runs</TableHead>
                        <TableHead className="text-right">Mean reward</TableHead>
                        <TableHead className="text-right">UCB score</TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {scores.map((s) => (
                        <TableRow key={s.name} className={s.name === data.strategy?.choice ? "bg-primary/5" : ""}>
                          <TableCell className="font-medium">{s.name}</TableCell>
                          <TableCell className="text-right tabular-nums">{s.runs}</TableCell>
                          <TableCell className="text-right tabular-nums">{s.mean_reward.toFixed(3)}</TableCell>
                          <TableCell className="text-right tabular-nums">{s.ucb === null ? "untried" : s.ucb.toFixed(3)}</TableCell>
                        </TableRow>
                      ))}
                    </TableBody>
                  </Table>
                </CardContent>
              )}
            </Card>
          )}
          {aside}
        </div>
    </div>
  );
}

/** Tokens in the compiled prompt per turn, against the budget. */
export function ContextChart({ session }: { session: string }) {
  const data = useOverview(session);
  if (!data) return null;
  const chart = data.turn_tokens.map((t) => ({ turn: t.index, context: t.context_tokens ?? 0, agent: t.agent ?? "orchestrator" }));
  const config: ChartConfig = { context: { label: "Context tokens", color: "var(--chart-3)" } };
  return (
    <>
        {chart.length > 0 && (
          <Card>
            <CardHeader>
              <CardTitle>Prompt size per turn</CardTitle>
              <CardDescription>
                Folio rebuilds the prompt from the graph every turn instead of letting the conversation grow, so it
                stays under the {data.budget.toLocaleString()}-token budget (dashed line). Pick a turn below to see
                exactly what was in it and why.
              </CardDescription>
            </CardHeader>
            <CardContent>
              <ChartContainer config={config} className="aspect-[5/2] w-full">
                <BarChart data={chart} accessibilityLayer>
                  <CartesianGrid vertical={false} />
                  <XAxis dataKey="turn" tickLine={false} axisLine={false} />
                  <YAxis tickLine={false} axisLine={false} width={44} />
                  <ChartTooltip content={<ChartTooltipContent labelFormatter={(v) => `Turn ${v}`} />} />
                  <ReferenceLine y={data.budget} stroke="var(--destructive)" strokeDasharray="4 4" />
                  <Bar dataKey="context" fill="var(--color-context)" radius={4} />
                </BarChart>
              </ChartContainer>
            </CardContent>
          </Card>
        )}
    </>
  );
}
