"use client";

import "@xyflow/react/dist/style.css";

import { useMemo, useState } from "react";
import {
  Background,
  Controls,
  type Edge,
  MarkerType,
  MiniMap,
  type Node,
  type OnNodesChange,
  Position,
  ReactFlow,
  type ReactFlowInstance,
} from "@xyflow/react";
import { RiCloseLine, RiSearchLine } from "@remixicon/react";

import { DerivationTree } from "@/components/derivation-tree";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { enc, useResource } from "@/lib/api";
import { type DerivedNode, type Graph, type GraphNode, fmtValue, labelColor, nodeTitle } from "@/lib/folio";

// Lenses: Memory and Agent work read left to right (what happened → what is true → what follows);
// Everything is a force layout of all labels.
const LENSES = {
  memory: {
    label: "Memory",
    columns: ["Event", "Fact", "Derived", "Rule"],
    about: "Left to right: events that happened, facts extracted from them, values derived from the facts, and the rules that compute them.",
  },
  agent: {
    label: "Agent work",
    columns: ["Goal", "Subgoal", "Doc", "Evidence", "Claim", "Question", "Artifact", "DeadEnd"],
    about: "Left to right: the task, the plan's subgoals, documents read, quotes taken as evidence, and the claims they support.",
  },
  all: {
    label: "Everything",
    columns: [] as string[],
    about: "Every node and relationship, placed by how they connect. Drag nodes to untangle them.",
  },
} as const;
type Lens = keyof typeof LENSES;

/** Edges followed by Trace: provenance and dependency. */
const TRACE = new Set(["DERIVED_FROM", "EXTRACTED_FROM", "COMPUTED_BY", "SUPPORTED_BY", "CONTRADICTED_BY", "FROM", "SUPERSEDES", "RESULT_OF", "DECOMPOSES", "ANSWERS"]);

const COL_W = 300;
const ROW_H = 46;
const MAX_FORCE = 400;
const MAX_LAYERED = 1500;

type P = { x: number; y: number };

/** Columns in lens order; each node sits at the mean height of its already placed neighbours. */
function layered(nodes: GraphNode[], cols: readonly string[], links: [number, number][]): P[] {
  const col = nodes.map((n) => cols.indexOf(n.label));
  const nbrs: number[][] = nodes.map(() => []);
  for (const [a, b] of links) {
    nbrs[a].push(b);
    nbrs[b].push(a);
  }
  const time = (n: GraphNode) =>
    String(n.props.occurred_at ?? n.props.valid_from ?? n.props.created_at ?? n.props.key ?? n.props.order ?? n.id);
  const pos: P[] = nodes.map(() => ({ x: 0, y: 0 }));
  const placed = new Set<number>();
  for (let c = 0; c < cols.length; c++) {
    const members = nodes.map((_, i) => i).filter((i) => col[i] === c);
    const want = new Map<number, number>();
    for (const i of members) {
      const ys = nbrs[i].filter((j) => placed.has(j)).map((j) => pos[j].y);
      want.set(i, ys.length ? ys.reduce((a, b) => a + b, 0) / ys.length : Infinity);
    }
    members.sort((a, b) => want.get(a)! - want.get(b)! || time(nodes[a]).localeCompare(time(nodes[b])));
    let y = -Infinity;
    let fallback = 0;
    for (const i of members) {
      const w = want.get(i)!;
      const target = Number.isFinite(w) ? w : Math.max(fallback, y + ROW_H);
      y = Math.max(target, y + ROW_H);
      fallback = y + ROW_H;
      pos[i] = { x: c * COL_W, y };
      placed.add(i);
    }
  }
  return pos;
}

/** Small deterministic force layout for the Everything lens. */
function force(n: number, edges: [number, number][]): P[] {
  const W = 1800;
  const H = 1200;
  const pos: P[] = Array.from({ length: n }, (_, i) => {
    const a = (2 * Math.PI * i) / Math.max(1, n);
    return { x: W / 2 + (W / 3) * Math.cos(a), y: H / 2 + (H / 3) * Math.sin(a) };
  });
  const k = Math.sqrt((W * H) / Math.max(1, n)) * 0.7;
  const iters = n > 200 ? 120 : 220;
  for (let it = 0; it < iters; it++) {
    const t = 1 - it / iters;
    const disp = pos.map(() => ({ x: 0, y: 0 }));
    for (let i = 0; i < n; i++) {
      for (let j = i + 1; j < n; j++) {
        const dx = pos[i].x - pos[j].x;
        const dy = pos[i].y - pos[j].y;
        const f = (k * k) / Math.max(0.01, dx * dx + dy * dy);
        disp[i].x += dx * f;
        disp[i].y += dy * f;
        disp[j].x -= dx * f;
        disp[j].y -= dy * f;
      }
    }
    for (const [a, b] of edges) {
      const dx = pos[a].x - pos[b].x;
      const dy = pos[a].y - pos[b].y;
      const f = Math.max(0.01, Math.hypot(dx, dy)) / k;
      disp[a].x -= dx * f * 0.5;
      disp[a].y -= dy * f * 0.5;
      disp[b].x += dx * f * 0.5;
      disp[b].y += dy * f * 0.5;
    }
    for (let i = 0; i < n; i++) {
      disp[i].x += (W / 2 - pos[i].x) * 0.02;
      disp[i].y += (H / 2 - pos[i].y) * 0.02;
      const d = Math.max(0.01, Math.hypot(disp[i].x, disp[i].y));
      const step = Math.min(d, 30 * t + 1);
      pos[i].x += (disp[i].x / d) * step;
      pos[i].y += (disp[i].y / d) * step;
    }
  }
  return pos;
}

/** Everything reachable from `start` along trace edges, upstream and downstream (directed, so it stays a path). */
function tracePath(start: string, edges: Graph["edges"]): Set<string> {
  const out = new Set([start]);
  for (const dir of ["down", "up"] as const) {
    const queue = [start];
    const seen = new Set([start]);
    while (queue.length) {
      const id = queue.shift()!;
      for (const e of edges) {
        if (!TRACE.has(e.type)) continue;
        const [from, to] = dir === "down" ? [e.source, e.target] : [e.target, e.source];
        if (from === id && !seen.has(to)) {
          seen.add(to);
          out.add(to);
          queue.push(to);
        }
      }
    }
  }
  return out;
}

function clip(s: string, n = 34) {
  return s.length > n ? `${s.slice(0, n - 1)}…` : s;
}

function NodePanel({
  node,
  graph,
  session,
  onPick,
  onClose,
}: {
  node: GraphNode;
  graph: Graph;
  session?: string;
  onPick: (id: string) => void;
  onClose: () => void;
}) {
  const key = node.label === "Derived" && typeof node.props.key === "string" ? node.props.key : null;
  const tree = useResource<DerivedNode>(session && key ? `/v1/derived/${enc(session)}/${enc(key)}/explain` : null);
  const byId = useMemo(() => new Map(graph.nodes.map((n) => [n.id, n])), [graph]);
  const links = graph.edges
    .filter((e) => e.source === node.id || e.target === node.id)
    .map((e) => ({ rel: e.type, out: e.source === node.id, other: byId.get(e.source === node.id ? e.target : e.source) }))
    .filter((l) => l.other)
    .slice(0, 30);
  const props = Object.entries(node.props).filter(
    ([k, v]) => !["id", "session", "embedding", "messages_json", "text", "value_json"].includes(k) && v !== null && v !== "",
  );
  return (
    <Card className="h-fit">
      <CardHeader className="flex flex-row items-start gap-2">
        <span className="mt-1 size-2.5 shrink-0 rounded-full" style={{ background: labelColor(node.label) }} />
        <div className="flex min-w-0 flex-1 flex-col gap-1">
          <CardTitle className="text-base leading-snug break-words">{nodeTitle(node)}</CardTitle>
          <Badge variant="outline" className="w-fit">
            {node.label}
          </Badge>
        </div>
        <Button variant="ghost" size="icon-sm" aria-label="Close" onClick={onClose}>
          <RiCloseLine />
        </Button>
      </CardHeader>
      <CardContent>
        <ScrollArea className="h-[30rem] pr-3">
          <div className="flex flex-col gap-4 text-sm">
            {typeof node.props.text === "string" && node.props.text !== nodeTitle(node) && (
              <p className="leading-relaxed">{node.props.text}</p>
            )}
            {tree.data && <DerivationTree node={tree.data} depth={1} />}
            {props.length > 0 && (
              <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1">
                {props.map(([k, v]) => (
                  <div key={k} className="contents">
                    <dt className="text-muted-foreground">{k.replaceAll("_", " ")}</dt>
                    <dd className="break-words">{fmtValue(v)}</dd>
                  </div>
                ))}
              </dl>
            )}
            {links.length > 0 && (
              <ul className="flex flex-col gap-1">
                {links.map((l, i) => (
                  <li key={i}>
                    <button
                      className="flex w-full items-center gap-2 rounded-md px-1.5 py-1 text-left hover:bg-muted"
                      onClick={() => onPick(l.other!.id)}
                    >
                      <span className="size-2 shrink-0 rounded-full" style={{ background: labelColor(l.other!.label) }} />
                      <span className="shrink-0 text-xs text-muted-foreground">
                        {l.out ? "" : "← "}
                        {l.rel.toLowerCase().replaceAll("_", " ")}
                        {l.out ? " →" : ""}
                      </span>
                      <span className="truncate">{nodeTitle(l.other!)}</span>
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </ScrollArea>
      </CardContent>
    </Card>
  );
}

/** How many nodes each lens would show. */
function lensSizes(graph: Graph): Record<Lens, number> {
  const count = (cols: readonly string[]) => graph.nodes.filter((n) => cols.includes(n.label)).length;
  return { memory: count(LENSES.memory.columns), agent: count(LENSES.agent.columns), all: graph.nodes.length };
}

export function GraphView({ graph, highlight, session }: { graph: Graph; highlight?: Set<string>; session?: string }) {
  const sizes = useMemo(() => lensSizes(graph), [graph]);
  // Open on a lens that has something in it.
  const [lens, setLens] = useState<Lens>(() => (sizes.memory ? "memory" : sizes.agent ? "agent" : "all"));
  const [selected, setSelected] = useState<string | null>(null);
  const [find, setFind] = useState("");
  const [flow, setFlow] = useState<ReactFlowInstance | null>(null);
  // Controlled nodes: keep the sizes React Flow measures, or it cannot draw edges or fit the view.
  const [dims, setDims] = useState<Record<string, { width: number; height: number }>>({});
  const onNodesChange: OnNodesChange = (changes) => {
    const sized = changes.getByType("dimensions").filter((c) => c.dimensions);
    if (sized.length === 0) return;
    setDims((prev) => {
      const next = { ...prev };
      for (const c of sized) next[c.id] = c.dimensions!;
      return next;
    });
  };
  const byId = useMemo(() => new Map(graph.nodes.map((n) => [n.id, n])), [graph]);
  const counts = useMemo(() => {
    const m = new Map<string, number>();
    for (const n of graph.nodes) m.set(n.label, (m.get(n.label) ?? 0) + 1);
    return m;
  }, [graph]);
  const trace = useMemo(() => (selected ? tracePath(selected, graph.edges) : null), [selected, graph]);

  const { nodes, edges, shown } = useMemo(() => {
    const cols: readonly string[] = LENSES[lens].columns;
    const picked =
      lens === "all"
        ? graph.nodes.slice(0, MAX_FORCE)
        : graph.nodes.filter((n) => cols.includes(n.label)).slice(0, MAX_LAYERED);
    const idx = new Map(picked.map((n, i) => [n.id, i]));
    const links = graph.edges.filter((e) => idx.has(e.source) && idx.has(e.target));
    const pairs = links.map((e) => [idx.get(e.source)!, idx.get(e.target)!] as [number, number]);
    const pos = lens === "all" ? force(picked.length, pairs) : layered(picked, cols, pairs);
    const lit = trace ?? highlight;
    const nodes: Node[] = picked.map((n, i) => {
      const on = !lit || lit.has(n.id);
      return {
        id: n.id,
        position: pos[i],
        measured: dims[n.id],
        data: { label: clip(nodeTitle(n)) },
        connectable: false,
        sourcePosition: lens === "all" ? undefined : Position.Right,
        targetPosition: lens === "all" ? undefined : Position.Left,
        style: {
          fontSize: 11,
          width: lens === "all" ? "auto" : 240,
          padding: "5px 10px",
          borderRadius: 8,
          textAlign: "left",
          color: "var(--foreground)",
          background: "var(--card)",
          border: "1px solid var(--border)",
          borderLeft: `4px solid ${labelColor(n.label)}`,
          boxShadow: n.id === selected ? `0 0 0 2px ${labelColor(n.label)}` : "none",
          opacity: on ? (n.props.active === false ? 0.5 : 1) : 0.15,
          transition: "opacity 150ms",
        },
      };
    });
    const edges: Edge[] = links.map((e, i) => {
      // Draw left to right: the node in the earlier column is the source.
      const [s, t] =
        lens !== "all" && cols.indexOf(byId.get(e.source)!.label) > cols.indexOf(byId.get(e.target)!.label)
          ? [e.target, e.source]
          : [e.source, e.target];
      const derived = e.type === "DERIVED_FROM";
      const on = !lit || (lit.has(e.source) && lit.has(e.target));
      const color = derived ? "var(--chart-2)" : "var(--muted-foreground)";
      return {
        id: `${e.source}-${e.type}-${e.target}-${i}`,
        source: s,
        target: t,
        animated: derived && !!trace && on,
        style: {
          stroke: color,
          strokeWidth: derived ? 1.6 : 1,
          strokeDasharray: e.type === "SUPERSEDES" ? "4 3" : undefined,
          opacity: on ? 0.8 : 0.06,
        },
        markerEnd: lens === "all" ? { type: MarkerType.ArrowClosed, color, width: 12, height: 12 } : undefined,
      };
    });
    return { nodes, edges, shown: picked.length };
  }, [graph, lens, trace, highlight, selected, byId, dims]);

  const matches = useMemo(() => {
    const q = find.trim().toLowerCase();
    if (!q) return [];
    return nodes.filter((n) => {
      const g = byId.get(n.id)!;
      return n.id.toLowerCase().includes(q) || nodeTitle(g).toLowerCase().includes(q);
    });
  }, [find, nodes, byId]);

  function focus(id: string) {
    setSelected(id);
    if (nodes.some((n) => n.id === id)) flow?.fitView({ nodes: [{ id }], duration: 400, maxZoom: 1.2 });
  }

  const sel = selected ? byId.get(selected) : null;
  const cols: readonly string[] = LENSES[lens].columns;

  return (
    <div className={`grid gap-4 ${sel ? "lg:grid-cols-[1fr_22rem]" : ""}`}>
      <div className="flex min-w-0 flex-col gap-3">
        <div className="flex flex-wrap items-center gap-3">
          <ToggleGroup
            value={[lens]}
            onValueChange={(v) => {
              const next = (v as string[])[0] as Lens | undefined;
              if (next) {
                setLens(next);
                setSelected(null);
              }
            }}
            variant="outline"
            size="sm"
          >
            {(Object.keys(LENSES) as Lens[]).map((l) => (
              <ToggleGroupItem key={l} value={l} disabled={sizes[l] === 0} className="gap-1.5">
                {LENSES[l].label}
                <span className="text-xs tabular-nums text-muted-foreground">{sizes[l]}</span>
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
          <form
            className="relative ml-auto w-full max-w-64"
            onSubmit={(e) => {
              e.preventDefault();
              if (matches[0]) focus(matches[0].id);
            }}
          >
            <RiSearchLine className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input value={find} onChange={(e) => setFind(e.target.value)} placeholder="Find a node" className="pl-8" />
            {find.trim() && (
              <span className="absolute top-1/2 right-2.5 -translate-y-1/2 text-xs text-muted-foreground">
                {matches.length}
              </span>
            )}
          </form>
        </div>
        <p className="text-sm text-muted-foreground">{LENSES[lens].about}</p>
        {lens !== "all" && (
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted-foreground">
            {cols
              .filter((c) => counts.get(c))
              .map((c) => (
                <span key={c} className="flex items-center gap-1.5">
                  <span className="size-2 rounded-full" style={{ background: labelColor(c) }} />
                  {c} <span className="tabular-nums">{counts.get(c)}</span>
                </span>
              ))}
            <span className="ml-auto">Click a node to light up where it came from and what depends on it</span>
          </div>
        )}
        <div className="h-[calc(100svh-19rem)] min-h-[30rem] overflow-hidden rounded-xl border bg-card">
          {shown === 0 ? (
            <div className="flex h-full items-center justify-center p-6 text-sm text-muted-foreground">
              Nothing of this kind in the session yet.
            </div>
          ) : (
            <ReactFlow
              key={lens}
              nodes={nodes}
              edges={edges}
              onInit={setFlow}
              onNodesChange={onNodesChange}
              fitView
              forceColorMode="light"
              minZoom={0.05}
              nodesConnectable={false}
              nodesDraggable={lens === "all"}
              onNodeClick={(_, n) => setSelected(n.id === selected ? null : n.id)}
              onPaneClick={() => setSelected(null)}
              proOptions={{ hideAttribution: true }}
            >
              <Background gap={20} color="var(--border)" />
              <MiniMap pannable zoomable nodeColor={(n) => labelColor(byId.get(n.id)?.label ?? "")} />
              <Controls showInteractive={false} />
            </ReactFlow>
          )}
        </div>
      </div>
      {sel && (
        <NodePanel node={sel} graph={graph} session={session} onPick={focus} onClose={() => setSelected(null)} />
      )}
    </div>
  );
}
