"use client";

import { useState } from "react";
import { toast } from "sonner";

import { ContextView } from "@/components/context-view";
import { useLiveRefresh } from "@/components/live";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty, EmptyDescription, EmptyHeader, EmptyTitle } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { Slider } from "@/components/ui/slider";
import { enc, post, useResource } from "@/lib/api";
import type { Snapshot } from "@/lib/folio";

type Turn = { id: string; index: number; agent: string; text: string | null; context_tokens: number | null; model: string | null };
type Filed = { id: string; label: string; text: string | null; how: string; tokens?: number };
type Ctx = Snapshot & { filed: Filed[]; turn: { agent: string | null; text: string | null; model: string | null } };
type RecallItem = { id: string; label: string; text: string; score: number; reason: string };

const HOW: Record<string, string> = { PRODUCED: "recorded", READ: "read", FILED_FROM: "filed away" };

function TurnContext({ session, turns }: { session: string; turns: Turn[] }) {
  const [picked, setPicked] = useState<number | null>(null);
  const idx = picked ?? turns.length - 1;
  const turn = turns[idx];
  const ctx = useResource<Ctx>(turn ? `/v1/sessions/${enc(session)}/context/${turn.index}` : null);
  const titles = Object.fromEntries((ctx.data?.included ?? []).map((i) => [i.id, i.text ?? i.id]));
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-4">
        <span className="text-sm font-medium">
          Turn {turn?.index} of {turns.at(-1)?.index}
        </span>
        <Badge variant="outline">{turn?.agent === "orchestrator" ? "orchestrator" : "sub-agent"}</Badge>
        <Slider
          className="min-w-48 flex-1"
          min={0}
          max={Math.max(0, turns.length - 1)}
          value={[idx]}
          onValueChange={(v) => setPicked(Array.isArray(v) ? v[0] : v)}
        />
      </div>
      {ctx.data && (
        <>
          <ContextView snap={ctx.data} titles={titles} />
          <Card>
            <CardHeader>
              <CardTitle>Filed in the graph this turn</CardTitle>
              <CardDescription>
                What the agent read, recorded or moved out of the prompt into the graph this turn. Filed items can be
                recalled later.
              </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-2">
              {ctx.data.filed.length === 0 && <p className="text-sm text-muted-foreground">Nothing was filed this turn.</p>}
              {ctx.data.filed.map((f) => (
                <div key={`${f.how}-${f.id}`} className="flex items-start gap-2 text-sm">
                  <Badge variant="secondary">{HOW[f.how] ?? f.how}</Badge>
                  <Badge variant="outline">{f.label}</Badge>
                  <span className="min-w-0 flex-1 truncate text-muted-foreground" title={f.text ?? undefined}>
                    {f.text ?? f.id}
                  </span>
                </div>
              ))}
              {ctx.data.turn?.text && (
                <p className="mt-2 rounded-lg bg-muted p-3 text-sm leading-relaxed whitespace-pre-wrap">{ctx.data.turn.text}</p>
              )}
            </CardContent>
          </Card>
        </>
      )}
      {ctx.error && <p className="text-sm text-muted-foreground">{ctx.error}</p>}
    </div>
  );
}

/** Compile a working set for a focus, and the agent's recall tool. */
export function CompileAndRecall({ session }: { session: string }) {
  const [focus, setFocus] = useState("");
  const [out, setOut] = useState<Ctx | null>(null);
  const [q, setQ] = useState("");
  const [items, setItems] = useState<RecallItem[] | null>(null);
  return (
    <div className="grid gap-6 xl:grid-cols-2">
      <Card>
        <CardHeader>
          <CardTitle>Compile a working set</CardTitle>
          <CardDescription>
            Type a focus and see what the context compiler would put in the agent&apos;s prompt, within the token
            budget, and why each item was picked.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3">
          <form
            className="flex gap-2"
            onSubmit={async (e) => {
              e.preventDefault();
              try {
                setOut(await post<Ctx>(`/v1/sessions/${enc(session)}/context`, { focus }));
              } catch (err) {
                toast.error((err as Error).message);
              }
            }}
          >
            <Input value={focus} onChange={(e) => setFocus(e.target.value)} placeholder="free breakfast for the Platform team" />
            <Button type="submit" disabled={!focus.trim()}>
              Compile
            </Button>
          </form>
          {out && (
            <p className="text-sm text-muted-foreground">
              {(out as unknown as { tokens_used: number }).tokens_used} of {(out as unknown as { budget: number }).budget} tokens,{" "}
              {out.included.length} items.
            </p>
          )}
          {out && (
            <ul className="flex flex-col gap-1.5 text-sm">
              {out.included.map((i) => (
                <li key={i.id} className="flex gap-2">
                  <Badge variant="secondary">{i.section}</Badge>
                  <span className="text-muted-foreground">{i.reason}</span>
                  <span className="truncate font-mono text-xs">{i.id}</span>
                </li>
              ))}
            </ul>
          )}
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>Recall</CardTitle>
          <CardDescription>
            The agent&apos;s recall tool: Relate vector search and full-text search together, over everything filed in
            this session.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3">
          <form
            className="flex gap-2"
            onSubmit={async (e) => {
              e.preventDefault();
              try {
                setItems(await post<RecallItem[]>(`/v1/sessions/${enc(session)}/recall`, { query: q, k: 8 }));
              } catch (err) {
                toast.error((err as Error).message);
              }
            }}
          >
            <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder="catering dietary policy" />
            <Button type="submit" disabled={!q.trim()}>
              Recall
            </Button>
          </form>
          {items?.length === 0 && <p className="text-sm text-muted-foreground">Nothing found.</p>}
          <ul className="flex flex-col gap-2">
            {items?.map((i) => (
              <li key={i.id} className="flex flex-col gap-0.5 rounded-lg border p-2 text-sm">
                <div className="flex items-center gap-2">
                  <Badge variant="outline">{i.label}</Badge>
                  <span className="ml-auto font-mono text-xs text-muted-foreground">{i.score.toFixed(3)}</span>
                </div>
                <span className="line-clamp-3">{i.text}</span>
              </li>
            ))}
          </ul>
        </CardContent>
      </Card>
    </div>
  );
}

/** For each agent turn: what was in its prompt and why, and what it filed in the graph. */
export function TurnHistory({ session }: { session: string }) {
  const turns = useResource<Turn[]>(`/v1/sessions/${enc(session)}/turns`);
  useLiveRefresh(turns.reload, ["turn", "verdict"], session, 1200);
  if (!turns.data) return null;
  if (turns.data.length === 0) {
    return (
      <Empty className="border">
        <EmptyHeader>
          <EmptyTitle>No agent turns yet</EmptyTitle>
          <EmptyDescription>
            This view needs an agent run. Start one in Run a task, or open the demo session, which has a finished run.
          </EmptyDescription>
        </EmptyHeader>
      </Empty>
    );
  }
  return <TurnContext session={session} turns={turns.data} />;
}
