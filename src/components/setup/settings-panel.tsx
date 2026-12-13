"use client";

import { useState } from "react";
import { toast } from "sonner";

import { useLiveRefresh } from "@/components/live";
import { PageHeader } from "@/components/page-header";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Field, FieldDescription, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { api, put, useResource } from "@/lib/api";

type Cfg = Record<string, Record<string, unknown>>;
type Provider = { id: string; name: string; env_var: string };
type View = {
  providers: Provider[];
  path: string;
  config: Cfg;
  defaults: Cfg;
  overrides: { env: string; key: string }[];
  restart_required: string[];
};

type Kind = "model" | "int" | "float" | "bool" | "text" | { options: string[] };
type F = { key: string; label: string; kind: Kind; help?: string; min?: number; max?: number; step?: number };
type Section = { id: string; title: string; description: string; restart?: boolean; fields: F[] };

const ROLE_HELP: Record<string, string> = {
  orchestrator: "Plans the task and runs the single-agent strategies.",
  extractor: "Turns events into facts and rules. Called most often: a cheap model fits.",
  subagent: "Works on one subgoal in the isolate strategy.",
  answer: "Answers questions from memory.",
  classifier: "Checks for give-ups when the heuristics are unsure. Cheap model.",
  judge: "Reserved for benchmark judging.",
};

const SECTIONS: Section[] = [
  {
    id: "models",
    title: "Models",
    description: "Pick a provider and a model for each role. Folio supports Google Gemini, OpenAI and Anthropic; put the key for each provider you use in .env. Gemini is the tested provider.",
    fields: ["orchestrator", "extractor", "subagent", "answer", "classifier", "judge"].map((r) => ({
      key: `models.${r}`,
      label: r[0].toUpperCase() + r.slice(1),
      kind: "model" as const,
      help: ROLE_HELP[r],
    })),
  },
  {
    id: "agents",
    title: "Agent",
    description: "Turn budgets, sub-agents, the strategy selector and the give-up detector.",
    fields: [
      { key: "agents.strategy", label: "Default strategy", kind: { options: ["auto", "isolate", "compile", "compile_summary"] }, help: "auto lets UCB1 choose per model." },
      { key: "agents.max_turns", label: "Turn budget per run", kind: "int", min: 1, max: 200 },
      { key: "agents.subagent_max_turns", label: "Turn budget per sub-agent", kind: "int", min: 1, max: 100 },
      { key: "agents.max_concurrent_subagents", label: "Sub-agents at once", kind: "int", min: 1, max: 8, help: "Keep 1 on the Gemini free tier." },
      { key: "agents.strategy_ucb_c", label: "UCB1 exploration", kind: "float", step: 0.1, min: 0 },
      { key: "agents.strategy_token_penalty", label: "Token penalty in the reward", kind: "float", step: 0.05, min: 0 },
      { key: "agents.giveup_confidence_threshold", label: "Classifier check below confidence", kind: "float", step: 0.05, min: 0, max: 1 },
    ],
  },
  {
    id: "context",
    title: "Context",
    description: "The prompt is rebuilt from the graph every turn under this budget. Caps are fractions of the budget per section.",
    fields: [
      { key: "context.budget_tokens", label: "Token budget", kind: "int", min: 500, step: 500 },
      { key: "context.recent_turns", label: "Recent turns kept verbatim", kind: "int", min: 1, max: 20 },
      { key: "context.subgoal_hops", label: "Hops around the active subgoal", kind: "int", min: 1, max: 4 },
      { key: "context.cap_pinned", label: "Goal and plan", kind: "float", step: 0.05, min: 0, max: 1 },
      { key: "context.cap_neighbourhood", label: "Around the subgoal", kind: "float", step: 0.05, min: 0, max: 1 },
      { key: "context.cap_derived", label: "Derived values", kind: "float", step: 0.05, min: 0, max: 1 },
      { key: "context.cap_frontier", label: "Open questions", kind: "float", step: 0.05, min: 0, max: 1 },
      { key: "context.cap_recalled", label: "Recalled items", kind: "float", step: 0.05, min: 0, max: 1 },
      { key: "context.cap_recent", label: "Recent turns", kind: "float", step: 0.05, min: 0, max: 1 },
      { key: "context.weights.rel", label: "Weight: relevance", kind: "float", step: 0.05, min: 0 },
      { key: "context.weights.graph", label: "Weight: graph proximity", kind: "float", step: 0.05, min: 0 },
      { key: "context.weights.recency", label: "Weight: recency", kind: "float", step: 0.05, min: 0 },
      { key: "context.weights.type", label: "Weight: item type", kind: "float", step: 0.05, min: 0 },
      { key: "context.compiler", label: "Compiled, derived-first answers", kind: "bool", help: "Off is the benchmark ablation: raw top-k." },
    ],
  },
  {
    id: "memory",
    title: "Recall and memory",
    description: "Retrieval, folding of large outputs, search memory and extraction batching.",
    fields: [
      { key: "recall.k", label: "Items per recall", kind: "int", min: 1, max: 50 },
      { key: "recall.proactive_k", label: "Proactive hints per turn", kind: "int", min: 0, max: 20 },
      { key: "recall.rrf_k", label: "Rank fusion constant", kind: "float", step: 5, min: 1 },
      { key: "recall.proactive", label: "Proactive recall", kind: "bool" },
      { key: "fold.max_inline_tokens", label: "Fold outputs longer than (tokens)", kind: "int", min: 100, step: 100 },
      { key: "search_memory.near_duplicate_threshold", label: "Repeated-search similarity", kind: "float", step: 0.01, min: 0, max: 1 },
      { key: "extract.batch_size", label: "Events per extractor call", kind: "int", min: 1, max: 50, help: "Bigger batches mean fewer calls." },
      { key: "replay.mode", label: "Replay cache", kind: { options: ["auto", "record", "replay", "off"] }, help: "auto reuses recorded calls and calls live on a miss." },
    ],
  },
  {
    id: "rate",
    title: "Rate limits",
    description: "Shared by every role and job. Defaults suit the Gemini free tier.",
    fields: [
      { key: "llm.rate_limit.requests_per_minute", label: "Requests per minute (per model)", kind: "int", min: 1 },
      { key: "llm.rate_limit.requests_per_day", label: "Requests per day (0 = no local limit)", kind: "int", min: 0 },
      { key: "llm.rate_limit.max_retries", label: "Retries on 429 or 5xx", kind: "int", min: 0, max: 20 },
      { key: "llm.rate_limit.backoff_initial_ms", label: "First backoff (ms)", kind: "int", min: 100, step: 500 },
      { key: "llm.rate_limit.backoff_max_ms", label: "Longest backoff (ms)", kind: "int", min: 1000, step: 1000 },
    ],
  },
  {
    id: "system",
    title: "Storage and tracing",
    description: "Opened once when the server starts: changes here are saved and apply after a restart.",
    restart: true,
    fields: [
      { key: "storage.db", label: "Working store", kind: "text" },
      { key: "storage.seed", label: "Committed store (seed)", kind: "text" },
      { key: "embeddings.model", label: "Embedding model", kind: "text", help: "local/bge-small-en-v1.5, or hash for no download." },
      { key: "embeddings.dims", label: "Embedding dimensions", kind: "int" },
      { key: "obs.trace_file", label: "Trace file", kind: "text" },
      { key: "obs.langsmith_project", label: "LangSmith project", kind: "text" },
      { key: "obs.capture_content", label: "Record prompt and response text in traces", kind: "bool" },
      { key: "http.addr", label: "API address", kind: "text", help: "The website expects 127.0.0.1:8787." },
    ],
  },
];

function get(c: Cfg | undefined, key: string): unknown {
  return key.split(".").reduce<unknown>((o, k) => (o && typeof o === "object" ? (o as Record<string, unknown>)[k] : undefined), c);
}

function setIn(c: Cfg, key: string, v: unknown): Cfg {
  const parts = key.split(".");
  const copy = structuredClone(c);
  let o = copy as Record<string, unknown>;
  for (const p of parts.slice(0, -1)) o = (o[p] ??= {}) as Record<string, unknown>;
  o[parts.at(-1)!] = v;
  return copy;
}

function ModelField({
  value,
  onChange,
  disabled,
  providers,
}: {
  value: string;
  onChange: (v: string) => void;
  disabled: boolean;
  providers: Provider[];
}) {
  const [provider, model] = value.includes("/") ? [value.slice(0, value.indexOf("/")), value.slice(value.indexOf("/") + 1)] : ["", value];
  const [list, setList] = useState<Record<string, string[]>>({});
  const id = `models-${provider || "none"}`;
  const set = (p: string, m: string) => onChange(p && m ? `${p}/${m}` : p ? `${p}/` : m);
  return (
    <div className="flex flex-wrap gap-2">
      <Select value={provider || null} disabled={disabled} onValueChange={(p) => set(String(p), model)}>
        <SelectTrigger className="w-40">
          <SelectValue placeholder="Provider">{providers.find((x) => x.id === provider)?.name ?? "Provider"}</SelectValue>
        </SelectTrigger>
        <SelectContent>
          {providers.map((p) => (
            <SelectItem key={p.id} value={p.id}>
              {p.name}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <Input
        value={model}
        list={id}
        disabled={disabled || !provider}
        placeholder={provider ? "model name" : "pick a provider first"}
        onChange={(e) => set(provider, e.target.value.trim())}
        className="min-w-48 flex-1 font-mono text-sm"
      />
      <datalist id={id}>
        {(list[provider] ?? []).map((m) => (
          <option key={m} value={m} />
        ))}
      </datalist>
      <Button
        type="button"
        variant="outline"
        size="sm"
        disabled={disabled || !provider}
        onClick={async () => {
          try {
            const r = await api<{ models: string[] }>(`/v1/models/${provider}`);
            setList({ ...list, [provider]: r.models });
            toast.message(`${r.models.length} models from ${provider}: pick one from the model field's suggestions`);
          } catch (e) {
            toast.error((e as Error).message);
          }
        }}
      >
        List models
      </Button>
    </div>
  );
}

export function SettingsPanel() {
  const { data, reload } = useResource<View>("/v1/config");
  const [draft, setDraft] = useState<Cfg | null>(null);
  const [base, setBase] = useState<Cfg | null>(null);
  const [saving, setSaving] = useState(false);
  useLiveRefresh(() => !draft && reload(), ["config"]);
  if (data && data.config !== base) {
    setBase(data.config);
    setDraft(structuredClone(data.config));
  }
  const overrides = new Map((data?.overrides ?? []).map((o) => [o.key, o.env]));
  const changed = SECTIONS.flatMap((s) => s.fields).filter(
    (f) => JSON.stringify(get(draft ?? undefined, f.key)) !== JSON.stringify(get(base ?? undefined, f.key)),
  );

  async function save() {
    if (!draft) return;
    let patch: Cfg = {};
    for (const f of changed) patch = setIn(patch, f.key, get(draft, f.key));
    setSaving(true);
    try {
      const r = await put<View>("/v1/config", patch);
      toast.success(
        r.restart_required.length ? `Saved. Restart to apply ${r.restart_required.join(", ")}.` : "Saved and applied",
      );
      setBase(null);
      reload();
    } catch (e) {
      toast.error((e as Error).message);
    } finally {
      setSaving(false);
    }
  }

  return (
    <>
      <PageHeader level={2}
        title="Settings"
        description={
          <>
            Saved to <code>{data?.path ?? "folio.toml"}</code>, comments kept. Most changes apply immediately, even to
            the next turn of a running agent; storage and tracing apply after a restart.
          </>
        }
      >
        <Button variant="outline" disabled={!changed.length} onClick={() => base && setDraft(structuredClone(base))}>
          Discard changes
        </Button>
        <Button disabled={!changed.length || saving} onClick={save}>
          Save {changed.length ? `${changed.length} change${changed.length === 1 ? "" : "s"}` : "changes"}
        </Button>
      </PageHeader>
      {data && data.restart_required.length > 0 && (
        <Alert variant="destructive">
          <AlertTitle>Restart required</AlertTitle>
          <AlertDescription>
            Saved changes to {data.restart_required.join(", ")} apply after you stop and rerun <code>npm run dev</code>.
          </AlertDescription>
        </Alert>
      )}
      {draft && (
        <Tabs defaultValue="models" className="flex flex-col gap-4">
          <TabsList className="flex-wrap">
            {SECTIONS.map((s) => (
              <TabsTrigger key={s.id} value={s.id}>
                {s.title}
              </TabsTrigger>
            ))}
          </TabsList>
          {SECTIONS.map((s) => (
            <TabsContent key={s.id} value={s.id}>
              <Card>
                <CardHeader>
                  <CardTitle className="flex items-center gap-2">
                    {s.title} {s.restart && <Badge variant="outline">restart required</Badge>}
                  </CardTitle>
                  <CardDescription>{s.description}</CardDescription>
                </CardHeader>
                <CardContent>
                  <FieldGroup className="grid gap-x-6 gap-y-5 md:grid-cols-2">
                    {s.fields.map((f) => {
                      const v = get(draft, f.key);
                      const env = overrides.get(f.key);
                      const def = get(data?.defaults, f.key);
                      const set = (nv: unknown) => setDraft(setIn(draft, f.key, nv));
                      return (
                        <Field key={f.key}>
                          <FieldLabel htmlFor={f.key}>{f.label}</FieldLabel>
                          {f.kind === "model" ? (
                            <ModelField value={String(v ?? "")} onChange={set} disabled={!!env} providers={data?.providers ?? []} />
                          ) : f.kind === "bool" ? (
                            <Switch id={f.key} checked={!!v} disabled={!!env} onCheckedChange={(c) => set(c)} />
                          ) : typeof f.kind === "object" ? (
                            <Select value={String(v)} disabled={!!env} onValueChange={(nv) => set(nv)}>
                              <SelectTrigger className="w-full">
                                <SelectValue />
                              </SelectTrigger>
                              <SelectContent>
                                {f.kind.options.map((o) => (
                                  <SelectItem key={o} value={o}>
                                    {o}
                                  </SelectItem>
                                ))}
                              </SelectContent>
                            </Select>
                          ) : (
                            <Input
                              id={f.key}
                              type={f.kind === "text" ? "text" : "number"}
                              min={f.min}
                              max={f.max}
                              step={f.step ?? (f.kind === "float" ? 0.01 : 1)}
                              value={String(v ?? "")}
                              disabled={!!env}
                              onChange={(e) =>
                                set(f.kind === "text" ? e.target.value : e.target.value === "" ? "" : Number(e.target.value))
                              }
                            />
                          )}
                          <FieldDescription>
                            {env ? (
                              <>
                                Set by <code>{env}</code> in .env, which wins over this setting.
                              </>
                            ) : (
                              <>
                                {f.help ? `${f.help} ` : ""}
                                {def !== undefined && JSON.stringify(def) !== JSON.stringify(v) && `Default: ${String(def)}.`}
                              </>
                            )}
                          </FieldDescription>
                        </Field>
                      );
                    })}
                  </FieldGroup>
                </CardContent>
              </Card>
            </TabsContent>
          ))}
        </Tabs>
      )}
    </>
  );
}
