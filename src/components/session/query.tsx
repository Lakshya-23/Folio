"use client";

import { useState } from "react";
import { RiPlayLine } from "@remixicon/react";

import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Textarea } from "@/components/ui/textarea";
import { post } from "@/lib/api";

type Result = { columns: string[]; rows: Record<string, unknown>[]; total: number; truncated: boolean; limit: number; ms: number };

const examples = (s: string) => [
  { label: "Nodes by label", q: `MATCH (n {session: $s}) RETURN labels(n)[0] AS label, count(*) AS n ORDER BY n DESC` },
  {
    label: "Why a value is what it is",
    q: `MATCH (d:Derived {session: $s})-[:DERIVED_FROM]->+(f:Fact)-[:EXTRACTED_FROM]->(e:Event)\nRETURN d.key AS value, f.subject + ' ' + f.predicate + ' ' + coalesce(f.object, '') AS fact, e.text AS event\nLIMIT 50`,
  },
  { label: "Superseded facts", q: `MATCH (new:Fact {session: $s})-[:SUPERSEDES]->(old:Fact)\nRETURN old.text AS before, new.text AS after, new.valid_from AS since ORDER BY since` },
  { label: "What was in turn 3's prompt", q: `MATCH (c:ContextSnapshot {session: $s, turn_index: 3})-[i:INCLUDED]->(n)\nRETURN i.section AS section, labels(n)[0] AS label, i.reason AS reason, i.tokens AS tokens ORDER BY section, i.rank` },
  { label: "Claims and their evidence", q: `MATCH (c:Claim {session: $s})-[:SUPPORTED_BY]->(e:Evidence)-[:FROM]->(d:Doc)\nRETURN c.text AS claim, e.quote AS quote, d.title AS document LIMIT 50` },
].map((x) => ({ ...x, s }));

function cell(v: unknown): string {
  if (v === null || v === undefined) return "—";
  if (typeof v === "object") return JSON.stringify(v);
  return String(v);
}

export function QuerySection({ session }: { session: string }) {
  const ex = examples(session);
  const [q, setQ] = useState(ex[0].q);
  const [res, setRes] = useState<Result | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  async function run() {
    setBusy(true);
    setErr(null);
    try {
      setRes(await post<Result>("/v1/query", { cypher: q, params: { s: session } }));
    } catch (e) {
      setErr((e as Error).message);
      setRes(null);
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="flex flex-col gap-6">
      <Card>
        <CardHeader>
          <CardTitle>Cypher query</CardTitle>
          <CardDescription>
            Ask the Relate store directly, in Cypher. Pick an example to start. Queries are read-only, and{" "}
            <code>$s</code> stands for this session&apos;s id.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3">
          <div className="flex flex-wrap gap-2">
            {ex.map((x) => (
              <Button key={x.label} variant="outline" size="sm" onClick={() => setQ(x.q)}>
                {x.label}
              </Button>
            ))}
          </div>
          <Textarea
            value={q}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={(e) => {
              if ((e.ctrlKey || e.metaKey) && e.key === "Enter") run();
            }}
            className="min-h-36 font-mono text-sm"
            spellCheck={false}
          />
          <div className="flex items-center gap-3">
            <Button onClick={run} disabled={busy || !q.trim()}>
              <RiPlayLine data-icon="inline-start" /> Run query
            </Button>
            <span className="text-xs text-muted-foreground">Ctrl+Enter runs it.</span>
            {res && (
              <span className="ml-auto text-xs text-muted-foreground">
                {res.total} row{res.total === 1 ? "" : "s"} in {res.ms} ms{res.truncated ? `, showing the first ${res.limit}` : ""}
              </span>
            )}
          </div>
          {err && (
            <Alert variant="destructive">
              <AlertDescription className="font-mono text-xs whitespace-pre-wrap">{err}</AlertDescription>
            </Alert>
          )}
        </CardContent>
      </Card>
      {res && (
        <Card>
          <CardContent className="overflow-x-auto pt-6">
            {res.rows.length === 0 ? (
              <p className="text-sm text-muted-foreground">No rows.</p>
            ) : (
              <Table>
                <TableHeader>
                  <TableRow>
                    {res.columns.map((c) => (
                      <TableHead key={c}>{c}</TableHead>
                    ))}
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {res.rows.map((r, i) => (
                    <TableRow key={i}>
                      {res.columns.map((c) => (
                        <TableCell key={c} className="max-w-md truncate align-top font-mono text-xs" title={cell(r[c])}>
                          {cell(r[c])}
                        </TableCell>
                      ))}
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            )}
          </CardContent>
        </Card>
      )}
    </div>
  );
}
