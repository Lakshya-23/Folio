"use client";

import { useMemo, useState, useSyncExternalStore } from "react";
import { RiRobot2Line, RiToolsLine, RiUser3Line } from "@remixicon/react";

import { ContextView } from "@/components/context-view";
import { DerivationTree } from "@/components/derivation-tree";
import { GraphView } from "@/components/graph-view";
import { Badge } from "@/components/ui/badge";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty, EmptyDescription, EmptyHeader, EmptyTitle } from "@/components/ui/empty";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Slider } from "@/components/ui/slider";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { type Message, type SessionExport, fmtValue, nodeTitle } from "@/lib/folio";

function MessageView({ m }: { m: Message }) {
  const Icon = m.role === "assistant" ? RiRobot2Line : m.role === "tool" ? RiToolsLine : RiUser3Line;
  return (
    <div className="flex gap-3">
      <Icon className="mt-1 size-4 shrink-0 text-muted-foreground" />
      <div className="flex min-w-0 flex-col gap-1">
        <span className="text-xs font-medium capitalize text-muted-foreground">{m.role}</span>
        {m.content && <p className="whitespace-pre-wrap break-words text-sm">{m.content}</p>}
        {m.tool_calls?.map((c) => (
          <code key={c.id} className="block rounded-md bg-muted px-2 py-1 text-xs break-all">
            {c.name}({JSON.stringify(c.arguments)})
          </code>
        ))}
      </div>
    </div>
  );
}

function Stat({ label, value }: { label: string; value: string | number }) {
  return (
    <div className="flex flex-col">
      <span className="text-xs text-muted-foreground">{label}</span>
      <span className="text-2xl font-semibold">{value}</span>
    </div>
  );
}

export function ReplayView({ data }: { data: SessionExport }) {
  const turns = data.turns;
  const [turn, setTurn] = useState(Math.max(0, turns.length - 1));
  // Deep link: /replay/<id>?tab=graph (read on the client; the page is static).
  const urlTab = useSyncExternalStore(
    () => () => {},
    () => new URLSearchParams(window.location.search).get("tab"),
    () => null,
  );
  const [picked, setPicked] = useState<string | null>(null);
  const tab = picked ?? urlTab ?? "overview";
  const titles = useMemo(() => Object.fromEntries(data.graph.nodes.map((n) => [n.id, nodeTitle(n)])), [data]);
  const snap = data.snapshots.find((s) => s.turn_index === (turns[turn]?.index ?? turn)) ?? data.snapshots.at(-1);
  const included = useMemo(() => new Set(snap?.included.map((i) => i.id) ?? []), [snap]);
  const metrics = useMemo(() => {
    const m = data.runs.at(-1)?.metrics;
    try {
      return m ? (JSON.parse(m) as Record<string, unknown>) : null;
    } catch {
      return null;
    }
  }, [data]);
  const tokensIn = turns.reduce((a, t) => a + (t.tokens_in ?? 0), 0);
  const peak = Math.max(0, ...turns.map((t) => t.context_tokens ?? 0));

  return (
    <Tabs value={tab} onValueChange={(v) => setPicked(String(v))} className="flex flex-col gap-4">
      <TabsList>
        <TabsTrigger value="overview">Overview</TabsTrigger>
        <TabsTrigger value="turns">Turns</TabsTrigger>
        <TabsTrigger value="context">Context</TabsTrigger>
        <TabsTrigger value="graph">Graph</TabsTrigger>
        <TabsTrigger value="derived">Derived</TabsTrigger>
      </TabsList>

      <TabsContent value="overview" className="flex flex-col gap-4">
        <Card>
          <CardContent className="grid grid-cols-2 gap-6 sm:grid-cols-5">
            <Stat label="Turns" value={turns.length} />
            <Stat label="Graph nodes" value={data.graph.nodes.length} />
            <Stat label="Derived values" value={data.derived.length} />
            <Stat label="Input tokens" value={tokensIn} />
            <Stat label="Peak context" value={peak} />
          </CardContent>
        </Card>
        {metrics && (
          <Card>
            <CardHeader>
              <CardTitle>Result</CardTitle>
              <CardDescription>
                {metrics.verified ? (
                  <Badge>verified</Badge>
                ) : (
                  <Badge variant="destructive">{String(metrics.abstained ?? "not verified")}</Badge>
                )}
              </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-2">
              <p className="whitespace-pre-wrap">{fmtValue(metrics.answer)}</p>
              {Array.isArray(metrics.claims) && metrics.claims.length > 0 && (
                <div className="flex flex-wrap gap-1">
                  {(metrics.claims as string[]).map((c) => (
                    <Badge key={c} variant="outline" className="font-mono">
                      {c}
                    </Badge>
                  ))}
                </div>
              )}
            </CardContent>
          </Card>
        )}
      </TabsContent>

      <TabsContent value="turns">
        {turns.length === 0 ? (
          <Empty>
            <EmptyHeader>
              <EmptyTitle>No agent turns</EmptyTitle>
              <EmptyDescription>This session was built in memory mode or by direct facts and rules.</EmptyDescription>
            </EmptyHeader>
          </Empty>
        ) : (
          <Card>
            <CardHeader>
              <CardTitle>
                Turn {turns[turn].index} <span className="text-muted-foreground">of {turns.length}</span>
              </CardTitle>
              <CardDescription>
                {turns[turn].model ?? "model unknown"}: {turns[turn].tokens_in ?? 0} tokens in, {turns[turn].tokens_out ?? 0} out,
                compiled context {turns[turn].context_tokens ?? 0} tokens
              </CardDescription>
              <Slider
                value={[turn]}
                min={0}
                max={turns.length - 1}
                onValueChange={(v) => setTurn(Array.isArray(v) ? v[0] : v)}
              />
            </CardHeader>
            <CardContent>
              <ScrollArea className="h-[32rem] pr-4">
                <div className="flex flex-col gap-4">
                  {(turns[turn].messages ?? []).map((m, i) => (
                    <MessageView key={i} m={m} />
                  ))}
                </div>
              </ScrollArea>
            </CardContent>
          </Card>
        )}
      </TabsContent>

      <TabsContent value="context">
        {snap ? (
          <ContextView snap={snap} titles={titles} />
        ) : (
          <Empty>
            <EmptyHeader>
              <EmptyTitle>No context snapshots</EmptyTitle>
            </EmptyHeader>
          </Empty>
        )}
      </TabsContent>

      <TabsContent value="graph">
        <GraphView graph={data.graph} highlight={included} />
      </TabsContent>

      <TabsContent value="derived" className="flex flex-col gap-3">
        {data.derived.length === 0 && (
          <Empty>
            <EmptyHeader>
              <EmptyTitle>No derived values</EmptyTitle>
            </EmptyHeader>
          </Empty>
        )}
        {data.derived.map((d) => (
          <Card key={d.key} size="sm">
            <CardContent>{d.tree ? <DerivationTree node={d.tree} /> : <span className="font-mono">{d.key}</span>}</CardContent>
          </Card>
        ))}
      </TabsContent>
    </Tabs>
  );
}
