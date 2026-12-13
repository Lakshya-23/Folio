"use client";

import { useState } from "react";
import { RiCheckLine, RiFileCopyLine } from "@remixicon/react";

import { PageHeader } from "@/components/page-header";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Table, TableBody, TableCell, TableRow } from "@/components/ui/table";
import { useResource } from "@/lib/api";

const TOOLS: [string, string][] = [
  ["folio_ingest", "Ingest natural-language events; facts, entities and rules are extracted from them."],
  ["folio_ask", "Answer a question from memory: derived values, current facts, related events."],
  ["folio_add_facts", "Assert or retract facts; dependent derived values are recomputed and listed."],
  ["folio_add_rule", "Add or replace a derivation rule (validated JSON, never free-form code)."],
  ["folio_get", "Current value of a derived key."],
  ["folio_explain", "How a derived value was computed, down to the source events."],
  ["folio_list_derived", "All derived values of a session."],
  ["folio_list_rules", "The rules of a session."],
  ["folio_verify", "Check every derived value against a from-scratch recompute."],
  ["folio_recall", "Hybrid vector and full-text recall over everything filed."],
];

function Command({ cmd }: { cmd: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <div className="flex items-start gap-2 rounded-xl border bg-muted/50 p-3">
      <code className="min-w-0 flex-1 font-mono text-sm break-all">{cmd}</code>
      <Button
        variant="outline"
        size="sm"
        onClick={async () => {
          await navigator.clipboard.writeText(cmd);
          setCopied(true);
          setTimeout(() => setCopied(false), 1500);
        }}
      >
        {copied ? <RiCheckLine data-icon="inline-start" /> : <RiFileCopyLine data-icon="inline-start" />}
        {copied ? "Copied" : "Copy"}
      </Button>
    </div>
  );
}

export function ConnectPanel() {
  const { data } = useResource<{ cwd: string | null; http_addr: string }>("/v1/status");
  const addr = data?.http_addr ?? "127.0.0.1:8787";
  const bin = data?.cwd ? `${data.cwd}/target/release/folio` : "/path/to/folio/target/release/folio";
  return (
    <>
      <PageHeader level={2}
        title="Connect Claude Code"
        description="Use Folio as Claude Code's memory over MCP."
      />
      <Card>
        <CardHeader>
          <CardTitle>While this website is running</CardTitle>
          <CardDescription>
            Run in a terminal. Claude Code and this site then share one memory.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3">
          <Command cmd={`claude mcp add --transport http folio http://${addr}/mcp`} />
          <p className="text-sm text-muted-foreground">
            Then, in Claude Code, try: “Use folio to record that RES-9 has rooms 1, 2 and 3, add a rule that 3 or more rooms
            get free breakfast, and explain whether RES-9 gets it.” Watch the session appear under Sessions.
          </p>
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>Without the website</CardTitle>
          <CardDescription>Claude Code starts Folio itself over stdio.</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3">
          <Command cmd={`claude mcp add folio -- ${bin} mcp`} />
          <Alert>
            <AlertTitle>Only one program can open the store at a time</AlertTitle>
            <AlertDescription>
              A Relate store has one writer. Use this form only when <code>npm run dev</code> is stopped; otherwise use the
              command above.
            </AlertDescription>
          </Alert>
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>Tools Claude Code gets</CardTitle>
          <CardDescription>Every tool takes a session name, so Claude can keep separate memories.</CardDescription>
        </CardHeader>
        <CardContent>
          <Table>
            <TableBody>
              {TOOLS.map(([n, d]) => (
                <TableRow key={n}>
                  <TableCell className="font-mono text-sm">{n}</TableCell>
                  <TableCell className="text-muted-foreground">{d}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </CardContent>
      </Card>
    </>
  );
}
