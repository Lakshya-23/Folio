"use client";

import { RiCheckboxCircleLine, RiCloseCircleLine } from "@remixicon/react";

import { Badge } from "@/components/ui/badge";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";

export type QResult = { id: string; question: string; expected: string; answer: string; correct: boolean; kind: string | null };

export function Yes({ ok, yes, no }: { ok: boolean; yes: string; no: string }) {
  return ok ? (
    <span className="inline-flex items-center gap-1.5 text-sm">
      <RiCheckboxCircleLine className="size-4 text-primary" /> {yes}
    </span>
  ) : (
    <span className="inline-flex items-center gap-1.5 text-sm text-muted-foreground">
      <RiCloseCircleLine className="size-4" /> {no}
    </span>
  );
}

/** The demo's questions with known answers, as scored by the last demo run. */
export function DemoAnswers({ questions, correct }: { questions: QResult[]; correct: number }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Demo answers</CardTitle>
        <CardDescription>
          {correct} of {questions.length} correct.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Question</TableHead>
              <TableHead>Kind</TableHead>
              <TableHead>Expected</TableHead>
              <TableHead>Folio answered</TableHead>
              <TableHead />
            </TableRow>
          </TableHeader>
          <TableBody>
            {questions.map((q) => (
              <TableRow key={q.id}>
                <TableCell className="max-w-sm whitespace-normal">{q.question}</TableCell>
                <TableCell>{q.kind && <Badge variant="outline">{q.kind}</Badge>}</TableCell>
                <TableCell className="font-medium">{q.expected}</TableCell>
                <TableCell className="max-w-sm whitespace-normal text-muted-foreground">{q.answer}</TableCell>
                <TableCell>
                  <Yes ok={q.correct} yes="correct" no="wrong" />
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </CardContent>
    </Card>
  );
}
