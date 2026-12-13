"use client";

import Link from "next/link";
import { useMemo, useState } from "react";
import { RiNodeTree } from "@remixicon/react";

import { GraphView } from "@/components/graph-view";
import { useLiveRefresh } from "@/components/live";
import { buttonVariants } from "@/components/ui/button";
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { enc, useResource } from "@/lib/api";
import type { Graph } from "@/lib/folio";

type AgentNodes = { agent: string; turns: number; tokens: number; nodes: { id: string; label: string; rel: string }[] };

const agentName = (a: string) => (a === "orchestrator" ? "Orchestrator" : `Sub-agent ${a.slice(-4)}`);

export function GraphSection({ session }: { session: string }) {
  const graph = useResource<Graph>(`/v1/sessions/${enc(session)}/graph?limit=1500`);
  const agents = useResource<AgentNodes[]>(`/v1/sessions/${enc(session)}/agents`);
  const [agent, setAgent] = useState("none");
  useLiveRefresh(
    () => (graph.reload(), agents.reload()),
    ["ingested", "facts", "rule", "derived", "tool", "fold", "plan", "subagent_done", "corpus", "reset"],
    session,
    1500,
  );
  const highlight = useMemo(() => {
    const a = agents.data?.find((x) => x.agent === agent);
    return a ? new Set(a.nodes.map((n) => n.id)) : undefined;
  }, [agents.data, agent]);

  if (graph.data && graph.data.nodes.length === 0) {
    return (
      <Empty className="border">
        <EmptyHeader>
          <EmptyMedia variant="icon">
            <RiNodeTree />
          </EmptyMedia>
          <EmptyTitle>The graph is empty</EmptyTitle>
          <EmptyDescription>Ingest events or run a task to fill it.</EmptyDescription>
        </EmptyHeader>
        <EmptyContent className="flex-row justify-center">
          <Link className={buttonVariants()} href={`/s/${enc(session)}/memory?tab=ingest`}>
            Ingest events
          </Link>
          <Link className={buttonVariants({ variant: "outline" })} href={`/s/${enc(session)}/agent?tab=run`}>
            Run a task
          </Link>
        </EmptyContent>
      </Empty>
    );
  }
  return (
    <div className="flex flex-col gap-3">
      {(agents.data?.length ?? 0) > 1 && (
        <div className="flex items-center gap-2 text-sm">
          <span className="text-muted-foreground">Highlight the nodes one agent touched</span>
          <Select value={agent} onValueChange={(v) => setAgent(String(v))}>
            <SelectTrigger size="sm" className="min-w-44">
              <SelectValue>{agent === "none" ? "No agent" : agentName(agent)}</SelectValue>
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="none">No agent</SelectItem>
              {agents.data!.map((a) => (
                <SelectItem key={a.agent} value={a.agent}>
                  {agentName(a.agent)} ({a.nodes.length} nodes)
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      )}
      {graph.data && <GraphView graph={graph.data} highlight={highlight} session={session} />}
    </div>
  );
}
