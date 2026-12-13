import { Badge } from "@/components/ui/badge";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Progress } from "@/components/ui/progress";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import type { Snapshot } from "@/lib/folio";

const ORDER = ["pinned", "neighbourhood", "derived", "frontier", "recalled", "recent"];

export function ContextView({ snap, titles }: { snap: Snapshot; titles: Record<string, string> }) {
  const sections = snap.sections ?? {};
  return (
    <div className="grid gap-4 lg:grid-cols-[18rem_1fr]">
      <Card>
        <CardHeader>
          <CardTitle>Budget</CardTitle>
          <CardDescription>
            {snap.tokens_used} of {snap.budget} tokens
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3">
          <Progress value={Math.min(100, (100 * snap.tokens_used) / Math.max(1, snap.budget))} />
          {ORDER.filter((s) => s in sections).map((s) => (
            <div key={s} className="flex items-center justify-between text-sm">
              <span className="capitalize">{s}</span>
              <span className="font-mono text-muted-foreground">{sections[s]}</span>
            </div>
          ))}
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>Included in the prompt</CardTitle>
          <CardDescription>Every item the compiler packed this turn, with its section and reason.</CardDescription>
        </CardHeader>
        <CardContent>
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Section</TableHead>
                <TableHead>Item</TableHead>
                <TableHead>Reason</TableHead>
                <TableHead className="text-right">Tokens</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {snap.included
                .filter((i) => i.id)
                .sort((a, b) => ORDER.indexOf(a.section) - ORDER.indexOf(b.section) || a.rank - b.rank)
                .map((i) => (
                  <TableRow key={`${i.section}-${i.id}`}>
                    <TableCell>
                      <Badge variant="secondary">{i.section}</Badge>
                    </TableCell>
                    <TableCell className="max-w-md truncate">
                      <span className="text-xs text-muted-foreground">{i.label} </span>
                      {titles[i.id] ?? i.text ?? i.id}
                    </TableCell>
                    <TableCell className="text-muted-foreground">{i.reason}</TableCell>
                    <TableCell className="text-right font-mono">{i.tokens}</TableCell>
                  </TableRow>
                ))}
            </TableBody>
          </Table>
        </CardContent>
      </Card>
    </div>
  );
}
