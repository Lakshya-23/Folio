// Types of `folio export` documents (schema folio-export/v1) and small helpers. Client-safe.

export type Props = Record<string, unknown>;

export type GraphNode = { id: string; label: string; props: Props };
export type GraphEdge = { source: string; target: string; type: string; props: Props };
export type Graph = { nodes: GraphNode[]; edges: GraphEdge[] };

export type ToolCall = { id: string; name: string; arguments: unknown };
export type Message = {
  role: "system" | "user" | "assistant" | "tool";
  content: string;
  tool_calls?: ToolCall[];
  tool_call_id?: string;
};

export type Turn = {
  id: string;
  index: number;
  model: string | null;
  tokens_in: number | null;
  tokens_out: number | null;
  context_tokens: number | null;
  text: string | null;
  messages: Message[] | null;
};

export type Included = {
  id: string;
  label: string;
  section: string;
  rank: number;
  tokens: number;
  reason: string;
  score: number;
  text?: string;
};

export type Snapshot = {
  id: string;
  turn_index: number;
  budget: number;
  tokens_used: number;
  sections: Record<string, number> | null;
  included: Included[];
};

export type FactNode = {
  type: "fact";
  id: string;
  subject: string;
  predicate: string;
  object: string | null;
  value_num: number | null;
  valid_from: string | null;
  active: boolean | null;
  source: { id: string; text: string; occurred_at: string | null } | null;
};

export type DerivedNode = {
  type: "derived";
  key: string;
  value: unknown;
  stale: boolean | null;
  version: number | null;
  computed_at: string | null;
  rule: { name: string; kind: string; key: string; expr?: string; description?: string; match?: Props } | null;
  rule_source_text: string | null;
  inputs: (DerivedNode | FactNode)[];
};

export type Derived = { key: string; value: unknown; stale: boolean | null; version: number | null; tree: DerivedNode | null };

export type RunInfo = { id: string; started_at: string | null; ended_at: string | null; metrics: string | null };

export type SessionExport = {
  schema: string;
  exported_at: string;
  session: Props | null;
  graph: Graph;
  turns: Turn[];
  snapshots: Snapshot[];
  derived: Derived[];
  runs: RunInfo[];
};

export type SessionSummary = {
  id: string;
  title: string;
  status: string;
  turns: number;
  nodes: number;
  derived: number;
};

export function fmtValue(v: unknown): string {
  if (v === null || v === undefined) return "—";
  if (typeof v === "string") return v;
  return JSON.stringify(v);
}

export function short(t: string | null | undefined): string {
  return t ? t.replace("T", " ").slice(0, 16) : "";
}

/** Chart palette slot per node label (theme `--chart-N` variables). */
const LABEL_COLORS: Record<string, string> = {
  Fact: "var(--chart-1)",
  Derived: "var(--chart-2)",
  Rule: "var(--chart-3)",
  Event: "var(--chart-4)",
  Entity: "var(--chart-5)",
  Claim: "var(--chart-2)",
  Doc: "var(--chart-4)",
  Artifact: "var(--chart-3)",
};

export function labelColor(label: string): string {
  return LABEL_COLORS[label] ?? "var(--muted-foreground)";
}

export function nodeTitle(n: GraphNode): string {
  const p = n.props;
  const pick = (k: string) => (typeof p[k] === "string" ? (p[k] as string) : undefined);
  return pick("key") ?? pick("name") ?? pick("title") ?? pick("text")?.slice(0, 80) ?? n.id;
}

