"use client";

import Link from "next/link";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import {
  RiAddLine,
  RiDeleteBinLine,
  RiEditLine,
  RiFunctionLine,
  RiRefreshLine,
  RiShieldCheckLine,
} from "@remixicon/react";

import { DerivationTree } from "@/components/derivation-tree";
import { useJob, useLiveRefresh } from "@/components/live";
import { JobStatus } from "@/components/session/job-status";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@/components/ui/alert-dialog";
import { Badge } from "@/components/ui/badge";
import { Button, buttonVariants } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Field, FieldDescription, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import { useUrlTab } from "@/hooks/use-url-tab";
import { type DerivedRow, type Job, del, enc, post, useResource } from "@/lib/api";
import { type DerivedNode, fmtValue } from "@/lib/folio";

type Spec = {
  name: string; kind: string; key: string; group_by?: string; agg?: string; days?: number; inputs?: string[]; expr?: string;
  description?: string; match?: { predicate: string; entity_type?: string; active_only?: boolean };
};
type Rule = { id: string; name: string; kind: string; spec: Spec; description: string | null; source_text: string | null; source_event: string | null; values: number };

const KINDS = ["count", "sum", "min", "max", "avg", "latest", "exists", "window", "expr"];
const KIND_HELP: Record<string, string> = {
  count: "how many active facts match, per group",
  sum: "sum of the facts' numeric values",
  min: "smallest numeric value",
  max: "largest numeric value",
  avg: "average numeric value",
  latest: "the most recent value",
  exists: "whether any matching fact is active",
  window: "an aggregate over the last N days",
  expr: "a formula over other derived values",
};

// ----- derived values with old → new changes ------------------------------------------------------

type Change = { from: unknown; to: unknown; at: number };

function useChanges(rows: DerivedRow[] | undefined) {
  const [prev, setPrev] = useState<DerivedRow[] | undefined>(undefined);
  const [changes, setChanges] = useState<Record<string, Change>>({});
  const [now, setNow] = useState(() => Date.now());
  if (rows !== prev) {
    setPrev(rows);
    if (prev && rows) {
      const old = new Map(prev.map((r) => [r.key, r.value]));
      const next = { ...changes };
      const t = now;
      for (const r of rows) {
        const before = old.has(r.key) ? old.get(r.key) : undefined;
        if (JSON.stringify(before) !== JSON.stringify(r.value)) next[r.key] = { from: before, to: r.value, at: t };
      }
      setChanges(next);
    }
  }
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, []);
  return (key: string) => {
    const c = changes[key];
    return c && now - c.at < 12_000 ? c : null;
  };
}

function DerivedCard({ session, onTab }: { session: string; onTab: (t: string) => void }) {
  const { data, reload } = useResource<DerivedRow[]>(`/v1/derived/${enc(session)}`);
  const demo = useResource<{ session: string | null }>("/v1/demo");
  const demoId = demo.data?.session;
  const [open, setOpen] = useState<string | null>(null);
  const tree = useResource<DerivedNode>(open ? `/v1/derived/${enc(session)}/${enc(open)}/explain` : null);
  const changeOf = useChanges(data);
  useLiveRefresh(() => (reload(), open && tree.reload()), ["derived", "facts", "rule", "ingested", "reset"], session, 400);
  return (
    <Card>
      <CardHeader>
        <CardTitle>Values</CardTitle>
        <CardDescription>
          A derived value is worked out, not read from text: for example how many rooms a reservation holds now, or
          whether it still gets free breakfast. Open one to see the rule and every fact and event behind it. A crossed
          out number shows a value that just changed.
        </CardDescription>
      </CardHeader>
      <CardContent>
        {data?.length ? (
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Key</TableHead>
                <TableHead>Value</TableHead>
                <TableHead>Rule</TableHead>
                <TableHead className="text-right">Version</TableHead>
                <TableHead />
              </TableRow>
            </TableHeader>
            <TableBody>
              {data.map((d) => {
                const c = changeOf(d.key);
                return (
                  <TableRow key={d.key} className={`transition-colors duration-700 ${c ? "bg-primary/10" : ""}`}>
                    <TableCell className="font-mono text-xs">{d.key}</TableCell>
                    <TableCell className="font-medium">
                      {c && c.from !== undefined && (
                        <span className="mr-1.5 text-muted-foreground line-through">{fmtValue(c.from)}</span>
                      )}
                      {fmtValue(d.value)}
                      {c && c.from === undefined && <Badge variant="secondary" className="ml-2">new</Badge>}
                      {d.stale && <Badge variant="destructive" className="ml-2">stale</Badge>}
                    </TableCell>
                    <TableCell className="text-muted-foreground">{d.rule}</TableCell>
                    <TableCell className="text-right tabular-nums">{d.version ?? 1}</TableCell>
                    <TableCell className="text-right">
                      <Button variant="ghost" size="sm" onClick={() => setOpen(d.key)}>
                        How was this computed?
                      </Button>
                    </TableCell>
                  </TableRow>
                );
              })}
            </TableBody>
          </Table>
        ) : (
          data && (
            <Empty className="border border-dashed">
              <EmptyHeader>
                <EmptyMedia variant="icon">
                  <RiFunctionLine />
                </EmptyMedia>
                <EmptyTitle>No derived values in this session</EmptyTitle>
                <EmptyDescription>
                  Derived values need facts and a rule. This session has none, usually because it was an agent run over
                  documents rather than a stream of events.
                </EmptyDescription>
              </EmptyHeader>
              <EmptyContent className="flex-row flex-wrap justify-center">
                {demoId && demoId !== session && (
                  <Link className={buttonVariants()} href={`/s/${enc(demoId)}/derive`}>
                    See the demo&apos;s derived values
                  </Link>
                )}
                <Button variant="outline" onClick={() => onTab("rules")}>
                  Add a rule
                </Button>
                <Link className={buttonVariants({ variant: "outline" })} href={`/s/${enc(session)}/memory?tab=ingest`}>
                  Add events
                </Link>
              </EmptyContent>
            </Empty>
          )
        )}
      </CardContent>
      <Sheet open={!!open} onOpenChange={(o) => !o && setOpen(null)}>
        <SheetContent className="sm:max-w-xl">
          <SheetHeader>
            <SheetTitle className="break-all font-mono">{open}</SheetTitle>
            <SheetDescription>The value, the rule that computed it, and every input down to the source events.</SheetDescription>
          </SheetHeader>
          <div className="overflow-auto px-4 pb-6">{tree.data && <DerivationTree node={tree.data} />}</div>
        </SheetContent>
      </Sheet>
    </Card>
  );
}

// ----- rules ----------------------------------------------------------------------------------------

type Form = {
  name: string; kind: string; predicate: string; entity_type: string; group_by: string; key: string; agg: string; days: string;
  inputs: string; expr: string; description: string; active_only: boolean;
};

const blank: Form = {
  name: "", kind: "count", predicate: "", entity_type: "", group_by: "subject", key: "", agg: "count", days: "30",
  inputs: "", expr: "", description: "", active_only: true,
};

function toForm(s: Spec): Form {
  return {
    ...blank,
    name: s.name, kind: s.kind, key: s.key, group_by: s.group_by ?? "subject", agg: s.agg ?? "count",
    days: s.days ? String(s.days) : "30", inputs: (s.inputs ?? []).join(", "), expr: s.expr ?? "",
    description: s.description ?? "", predicate: s.match?.predicate ?? "", entity_type: s.match?.entity_type ?? "",
    active_only: s.match?.active_only ?? true,
  };
}

function toSpec(f: Form): Spec {
  const slot = f.group_by === "none" ? "" : `:{${f.group_by}}`;
  const key = f.key.trim() || `${f.name.trim()}${f.kind === "expr" ? "" : slot}`;
  const s: Spec = { name: f.name.trim(), kind: f.kind, key };
  if (f.description.trim()) s.description = f.description.trim();
  if (f.kind === "expr") {
    s.inputs = f.inputs.split(",").map((x) => x.trim()).filter(Boolean);
    s.expr = f.expr.trim();
  } else {
    s.match = { predicate: f.predicate.trim(), active_only: f.active_only };
    if (f.entity_type.trim()) s.match.entity_type = f.entity_type.trim();
    s.group_by = f.group_by;
    if (f.kind === "window") {
      s.agg = f.agg;
      s.days = Number(f.days) || 30;
    }
  }
  return s;
}

function RuleDialog({
  session, open, onOpenChange, initial,
}: { session: string; open: boolean; onOpenChange: (o: boolean) => void; initial: Rule | null }) {
  const [form, setForm] = useState<Form>(initial ? toForm(initial.spec) : blank);
  const [json, setJson] = useState(initial ? JSON.stringify(initial.spec, null, 2) : "");
  const [mode, setMode] = useState("form");
  const [source, setSource] = useState(initial?.source_text ?? "");
  const [busy, setBusy] = useState(false);
  const set = (k: keyof Form) => (v: string | boolean) => setForm({ ...form, [k]: v });
  const aggregate = form.kind !== "expr";

  async function save(e: React.FormEvent) {
    e.preventDefault();
    let spec: unknown;
    try {
      spec = mode === "json" ? JSON.parse(json) : toSpec(form);
    } catch {
      toast.error("The JSON is not valid.");
      return;
    }
    setBusy(true);
    try {
      const r = await post<{ rule: string; report: { changed: string[] } }>(`/v1/sessions/${enc(session)}/rules`, {
        spec,
        source_text: source.trim() || undefined,
      });
      toast.success(`Rule ${r.rule} saved: ${r.report.changed.length} values computed`);
      onOpenChange(false);
    } catch (err) {
      toast.error((err as Error).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-2xl">
        <form onSubmit={save} className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>{initial ? `Edit rule ${initial.name}` : "Add a rule"}</DialogTitle>
            <DialogDescription>
              Rules are data, not code: Folio compiles them to parameterized queries and recomputes their values when the
              facts they read change. Saving a rule with an existing name replaces it.
            </DialogDescription>
          </DialogHeader>
          <Tabs
            value={mode}
            onValueChange={(v) => {
              if (v === "json") setJson(JSON.stringify(toSpec(form), null, 2));
              setMode(String(v));
            }}
          >
            <TabsList>
              <TabsTrigger value="form">Form</TabsTrigger>
              <TabsTrigger value="json">JSON</TabsTrigger>
            </TabsList>
            <TabsContent value="form" className="pt-3">
              <FieldGroup>
                <div className="grid gap-4 sm:grid-cols-2">
                  <Field>
                    <FieldLabel htmlFor="r-name">Name</FieldLabel>
                    <Input id="r-name" required value={form.name} onChange={(e) => set("name")(e.target.value)} placeholder="rooms_booked" />
                  </Field>
                  <Field>
                    <FieldLabel>Kind</FieldLabel>
                    <Select value={form.kind} onValueChange={(v) => set("kind")(String(v))}>
                      <SelectTrigger className="w-full">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {KINDS.map((k) => (
                          <SelectItem key={k} value={k}>
                            {k}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                    <FieldDescription>{KIND_HELP[form.kind]}</FieldDescription>
                  </Field>
                </div>
                {aggregate ? (
                  <>
                    <div className="grid gap-4 sm:grid-cols-3">
                      <Field>
                        <FieldLabel htmlFor="r-pred">Fact predicate</FieldLabel>
                        <Input id="r-pred" required value={form.predicate} onChange={(e) => set("predicate")(e.target.value)} placeholder="has_room" />
                      </Field>
                      <Field>
                        <FieldLabel htmlFor="r-type">Subject type</FieldLabel>
                        <Input id="r-type" value={form.entity_type} onChange={(e) => set("entity_type")(e.target.value)} placeholder="Reservation" />
                      </Field>
                      <Field>
                        <FieldLabel>Per</FieldLabel>
                        <Select value={form.group_by} onValueChange={(v) => set("group_by")(String(v))}>
                          <SelectTrigger className="w-full">
                            <SelectValue />
                          </SelectTrigger>
                          <SelectContent>
                            <SelectItem value="subject">subject</SelectItem>
                            <SelectItem value="object">object</SelectItem>
                            <SelectItem value="none">none (one value)</SelectItem>
                          </SelectContent>
                        </Select>
                      </Field>
                    </div>
                    {form.kind === "window" && (
                      <div className="grid gap-4 sm:grid-cols-2">
                        <Field>
                          <FieldLabel>Aggregate</FieldLabel>
                          <Select value={form.agg} onValueChange={(v) => set("agg")(String(v))}>
                            <SelectTrigger className="w-full">
                              <SelectValue />
                            </SelectTrigger>
                            <SelectContent>
                              {["count", "sum", "min", "max", "avg", "exists"].map((a) => (
                                <SelectItem key={a} value={a}>
                                  {a}
                                </SelectItem>
                              ))}
                            </SelectContent>
                          </Select>
                        </Field>
                        <Field>
                          <FieldLabel htmlFor="r-days">Days</FieldLabel>
                          <Input id="r-days" type="number" min={1} value={form.days} onChange={(e) => set("days")(e.target.value)} />
                        </Field>
                      </div>
                    )}
                    <label className="flex items-center gap-2 text-sm">
                      <Switch checked={form.active_only} onCheckedChange={set("active_only")} /> Only current facts (skip
                      superseded and retracted ones)
                    </label>
                  </>
                ) : (
                  <div className="grid gap-4 sm:grid-cols-2">
                    <Field>
                      <FieldLabel htmlFor="r-in">Inputs</FieldLabel>
                      <Input id="r-in" required value={form.inputs} onChange={(e) => set("inputs")(e.target.value)} placeholder="rooms_booked:{subject}" />
                      <FieldDescription>Key templates of other derived values, comma separated.</FieldDescription>
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="r-expr">Expression</FieldLabel>
                      <Input id="r-expr" required value={form.expr} onChange={(e) => set("expr")(e.target.value)} placeholder="rooms_booked >= 3" />
                      <FieldDescription>Comparisons, and, or, not, + − × ÷ over input names.</FieldDescription>
                    </Field>
                  </div>
                )}
                <div className="grid gap-4 sm:grid-cols-2">
                  <Field>
                    <FieldLabel htmlFor="r-key">Key template</FieldLabel>
                    <Input
                      id="r-key"
                      value={form.key}
                      onChange={(e) => set("key")(e.target.value)}
                      placeholder={toSpec(form).key || "rooms_booked:{subject}"}
                    />
                    <FieldDescription>Empty uses the placeholder shown.</FieldDescription>
                  </Field>
                  <Field>
                    <FieldLabel htmlFor="r-desc">Description</FieldLabel>
                    <Input id="r-desc" value={form.description} onChange={(e) => set("description")(e.target.value)} placeholder="Rooms held per reservation" />
                  </Field>
                </div>
              </FieldGroup>
            </TabsContent>
            <TabsContent value="json" className="pt-3">
              <Textarea value={json} onChange={(e) => setJson(e.target.value)} className="min-h-56 font-mono text-xs" />
            </TabsContent>
          </Tabs>
          <Field>
            <FieldLabel htmlFor="r-src">Where the rule comes from</FieldLabel>
            <Input id="r-src" value={source} onChange={(e) => setSource(e.target.value)} placeholder="Hotel policy: 3 or more rooms get free breakfast." />
          </Field>
          <DialogFooter>
            <Button type="submit" disabled={busy}>
              Save rule
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function RulesCard({ session }: { session: string }) {
  const { data, reload } = useResource<Rule[]>(`/v1/sessions/${enc(session)}/rules`);
  const [editing, setEditing] = useState<Rule | null>(null);
  const [open, setOpen] = useState(false);
  useLiveRefresh(reload, ["rule", "ingested", "reset"], session, 500);
  return (
    <Card>
      <CardHeader className="flex flex-row items-start justify-between gap-4">
        <div className="flex flex-col gap-1.5">
          <CardTitle>Rules</CardTitle>
          <CardDescription>
            A rule says how to compute a value: count, sum, latest, a time window, or a formula over other values. Rules
            are stored as data and compiled to Cypher, never run as model-written code. The extractor writes them from
            policy text such as &ldquo;3 or more rooms get free breakfast&rdquo;.
          </CardDescription>
        </div>
        <Button
          size="sm"
          onClick={() => {
            setEditing(null);
            setOpen(true);
          }}
        >
          <RiAddLine data-icon="inline-start" /> Add rule
        </Button>
      </CardHeader>
      <CardContent>
        {data?.length ? (
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Rule</TableHead>
                <TableHead>Kind</TableHead>
                <TableHead>Definition</TableHead>
                <TableHead className="text-right">Values</TableHead>
                <TableHead />
              </TableRow>
            </TableHeader>
            <TableBody>
              {data.map((r) => (
                <TableRow key={r.id}>
                  <TableCell>
                    <div className="flex flex-col">
                      <span className="font-mono text-sm">{r.name}</span>
                      {r.source_text && <span className="max-w-xs truncate text-xs text-muted-foreground" title={r.source_text}>“{r.source_text}”</span>}
                    </div>
                  </TableCell>
                  <TableCell>
                    <Badge variant="outline">{r.kind}</Badge>
                  </TableCell>
                  <TableCell className="max-w-xs truncate font-mono text-xs text-muted-foreground">
                    {r.spec?.expr ?? (r.spec?.match ? `${r.spec.match.predicate} per ${r.spec.group_by ?? "subject"}` : "")}
                  </TableCell>
                  <TableCell className="text-right tabular-nums">{r.values}</TableCell>
                  <TableCell className="text-right">
                    <div className="flex justify-end gap-1">
                      <Button
                        variant="ghost"
                        size="icon-sm"
                        aria-label={`Edit ${r.name}`}
                        onClick={() => {
                          setEditing(r);
                          setOpen(true);
                        }}
                      >
                        <RiEditLine />
                      </Button>
                      <AlertDialog>
                        <AlertDialogTrigger render={<Button variant="ghost" size="icon-sm" aria-label={`Delete ${r.name}`} />}>
                          <RiDeleteBinLine />
                        </AlertDialogTrigger>
                        <AlertDialogContent>
                          <AlertDialogHeader>
                            <AlertDialogTitle>Delete rule {r.name}?</AlertDialogTitle>
                            <AlertDialogDescription>
                              Its {r.values} derived values are removed, and values computed from them are recomputed
                              without them.
                            </AlertDialogDescription>
                          </AlertDialogHeader>
                          <AlertDialogFooter>
                            <AlertDialogCancel>Keep it</AlertDialogCancel>
                            <AlertDialogAction
                              variant="destructive"
                              onClick={async () => {
                                try {
                                  await del(`/v1/sessions/${enc(session)}/rules/${enc(r.name)}`);
                                  toast.success(`Deleted rule ${r.name}`);
                                } catch (e) {
                                  toast.error((e as Error).message);
                                }
                              }}
                            >
                              Delete rule
                            </AlertDialogAction>
                          </AlertDialogFooter>
                        </AlertDialogContent>
                      </AlertDialog>
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        ) : (
          <p className="text-sm text-muted-foreground">No rules yet.</p>
        )}
      </CardContent>
      {open && <RuleDialog key={editing?.id ?? "new"} session={session} open={open} onOpenChange={setOpen} initial={editing} />}
    </Card>
  );
}

// ----- facts by hand -------------------------------------------------------------------------------

function FactCard({ session }: { session: string }) {
  const [f, setF] = useState({ op: "assert", subject: "", predicate: "", object: "", value: "", type: "", functional: false });
  const set = (k: string) => (v: string | boolean) => setF({ ...f, [k]: v });
  async function apply(e: React.FormEvent) {
    e.preventDefault();
    const op =
      f.op === "assert"
        ? {
            op: "assert", subject: f.subject.trim(), predicate: f.predicate.trim(), object: f.object.trim() || undefined,
            value_num: f.value.trim() ? Number(f.value) : undefined, entity_type: f.type.trim() || undefined, functional: f.functional,
          }
        : { op: "retract", subject: f.subject.trim(), predicate: f.predicate.trim(), object: f.object.trim() || undefined };
    try {
      const r = await post<{ report: { changed: string[]; superseded: number } }>(`/v1/sessions/${enc(session)}/facts`, { ops: [op] });
      toast.success(
        `${f.op === "assert" ? "Fact recorded" : "Fact retracted"}${r.report.superseded ? `, ${r.report.superseded} superseded` : ""}. ${r.report.changed.length} derived values changed.`,
      );
    } catch (err) {
      toast.error((err as Error).message);
    }
  }
  return (
    <Card>
      <CardHeader>
        <CardTitle>Try a change</CardTitle>
        <CardDescription>
          Add or retract a fact by hand, then open Values: everything that depends on it is recomputed at once. This is
          what happens when a cancellation arrives that never mentions the value it changes.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <form onSubmit={apply}>
          <FieldGroup>
            <Tabs value={f.op} onValueChange={(v) => set("op")(String(v))}>
              <TabsList>
                <TabsTrigger value="assert">Assert</TabsTrigger>
                <TabsTrigger value="retract">Retract</TabsTrigger>
              </TabsList>
            </Tabs>
            <div className="grid gap-4 sm:grid-cols-3">
              <Field>
                <FieldLabel htmlFor="f-s">Subject</FieldLabel>
                <Input id="f-s" required value={f.subject} onChange={(e) => set("subject")(e.target.value)} placeholder="RES-1" />
              </Field>
              <Field>
                <FieldLabel htmlFor="f-p">Predicate</FieldLabel>
                <Input id="f-p" required value={f.predicate} onChange={(e) => set("predicate")(e.target.value)} placeholder="has_room" />
              </Field>
              <Field>
                <FieldLabel htmlFor="f-o">Object</FieldLabel>
                <Input id="f-o" value={f.object} onChange={(e) => set("object")(e.target.value)} placeholder={f.op === "retract" ? "empty retracts all" : "104"} />
              </Field>
            </div>
            {f.op === "assert" && (
              <div className="grid items-end gap-4 sm:grid-cols-3">
                <Field>
                  <FieldLabel htmlFor="f-v">Number</FieldLabel>
                  <Input id="f-v" type="number" value={f.value} onChange={(e) => set("value")(e.target.value)} placeholder="for sums" />
                </Field>
                <Field>
                  <FieldLabel htmlFor="f-t">Subject type</FieldLabel>
                  <Input id="f-t" value={f.type} onChange={(e) => set("type")(e.target.value)} placeholder="Reservation" />
                </Field>
                <label className="flex items-center gap-2 pb-2 text-sm">
                  <Switch checked={f.functional} onCheckedChange={set("functional")} /> One value at a time
                </label>
              </div>
            )}
            <Button type="submit" className="self-start">
              {f.op === "assert" ? "Record fact" : "Retract fact"}
            </Button>
          </FieldGroup>
        </form>
      </CardContent>
    </Card>
  );
}

// ----- section ---------------------------------------------------------------------------------------

type Mismatch = { key: string; stored: unknown; expected: unknown; stale: boolean };

const TABS = ["values", "rules", "change"] as const;

export function DeriveSection({ session }: { session: string }) {
  const [tab, setTab] = useUrlTab(TABS, "values");
  const [jobId, setJobId] = useState<string | null>(null);
  const job = useJob(jobId);
  const verify = job?.kind === "verify" && job.status === "done" ? (job.result as { checked: number; mismatches: Mismatch[] }) : null;
  async function start(kind: "verify" | "recompute") {
    try {
      const r = await post<{ job: Job }>(`/v1/sessions/${enc(session)}/${kind}`);
      setJobId(r.job.id);
    } catch (e) {
      toast.error((e as Error).message);
    }
  }
  return (
    <Tabs value={tab} onValueChange={(v) => setTab(String(v))} className="flex flex-col gap-6">
      <div className="flex flex-wrap items-center gap-2">
        <TabsList>
          <TabsTrigger value="values">Values</TabsTrigger>
          <TabsTrigger value="rules">Rules</TabsTrigger>
          <TabsTrigger value="change">Try a change</TabsTrigger>
        </TabsList>
        <Button
          variant="outline"
          size="sm"
          className="ml-auto"
          title="Recompute every derived value now"
          onClick={() => start("recompute")}
        >
            <RiRefreshLine data-icon="inline-start" /> Recompute all
        </Button>
        <Button
          variant="outline"
          size="sm"
          title="Recompute every value from scratch and compare with the stored ones"
          onClick={() => start("verify")}
        >
          <RiShieldCheckLine data-icon="inline-start" /> Check against a full recompute
        </Button>
      </div>
      <JobStatus job={job} />
      {verify && (
        <Alert variant={verify.mismatches.length ? "destructive" : "default"}>
          <AlertTitle>
            {verify.mismatches.length
              ? `${verify.mismatches.length} of ${verify.checked} values differ`
              : `All ${verify.checked} stored values match a full recompute`}
          </AlertTitle>
          {verify.mismatches.length > 0 && (
            <AlertDescription>
              {verify.mismatches.slice(0, 8).map((m) => (
                <div key={m.key} className="font-mono text-xs">
                  {m.key}: stored {fmtValue(m.stored)}, expected {fmtValue(m.expected)}
                </div>
              ))}
            </AlertDescription>
          )}
        </Alert>
      )}
      <TabsContent value="values">
        <DerivedCard session={session} onTab={setTab} />
      </TabsContent>
      <TabsContent value="rules">
        <RulesCard session={session} />
      </TabsContent>
      <TabsContent value="change">
        <FactCard session={session} />
      </TabsContent>
    </Tabs>
  );
}
