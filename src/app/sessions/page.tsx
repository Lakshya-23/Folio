"use client";

import Link from "next/link";
import { useState } from "react";
import { toast } from "sonner";
import { RiAddLine, RiDeleteBinLine, RiFolderOpenLine, RiListCheck3 } from "@remixicon/react";

import { forgetSession } from "@/components/app-shell";
import { useLiveEvents } from "@/components/live";
import { NewSessionDialog } from "@/components/new-session-dialog";
import { PageHeader } from "@/components/page-header";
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
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { type SessionRow, del, enc, since, useResource } from "@/lib/api";
import { sessionName } from "@/lib/sections";

function DeleteSession({ s, onDone }: { s: SessionRow; onDone: () => void }) {
  return (
    <AlertDialog>
      <AlertDialogTrigger render={<Button variant="ghost" size="icon-sm" aria-label={`Delete ${s.id}`} />}>
        <RiDeleteBinLine />
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Delete {s.title || s.id}?</AlertDialogTitle>
          <AlertDialogDescription>
            This removes the session and its {s.nodes} graph nodes (events, facts, rules, derived values, agent turns)
            from the working store. The committed demo store is not touched.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Keep it</AlertDialogCancel>
          <AlertDialogAction
            variant="destructive"
            onClick={async () => {
              try {
                await del(`/v1/sessions/${enc(s.id)}`);
                forgetSession(s.id);
                toast.success(`Deleted ${s.id}`);
                onDone();
              } catch (e) {
                toast.error((e as Error).message);
              }
            }}
          >
            Delete session
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

export default function SessionsPage() {
  const { data, reload, loading } = useResource<SessionRow[]>("/v1/sessions");
  const demo = useResource<{ session: string | null }>("/v1/demo");
  const [open, setOpen] = useState(false);
  useLiveEvents(() => reload(), ["session", "reset", "verdict", "ingested"]);
  return (
    <>
      <PageHeader
        icon={RiListCheck3}
        title="All sessions"
        description="Each session is a separate memory with its own events, facts, rules and agent runs. The demo session comes with the repository; the rest are ones you made."
      >
        <Button onClick={() => setOpen(true)}>
          <RiAddLine data-icon="inline-start" /> New session
        </Button>
      </PageHeader>
      {!loading && data?.length === 0 ? (
        <Empty className="border">
          <EmptyHeader>
            <EmptyMedia variant="icon">
              <RiFolderOpenLine />
            </EmptyMedia>
            <EmptyTitle>No sessions yet</EmptyTitle>
            <EmptyDescription>Run the demo or create one.</EmptyDescription>
          </EmptyHeader>
          <EmptyContent>
            <Button onClick={() => setOpen(true)}>New session</Button>
          </EmptyContent>
        </Empty>
      ) : (
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Session</TableHead>
              <TableHead>Status</TableHead>
              <TableHead className="text-right">Events</TableHead>
              <TableHead className="text-right">Derived</TableHead>
              <TableHead className="text-right">Agent turns</TableHead>
              <TableHead className="text-right">Nodes</TableHead>
              <TableHead>Created</TableHead>
              <TableHead />
            </TableRow>
          </TableHeader>
          <TableBody>
            {(data ?? []).map((s) => (
              <TableRow key={s.id}>
                <TableCell>
                  <Link href={`/s/${enc(s.id)}/graph`} className="flex flex-col hover:underline">
                    <span className="font-medium">{sessionName(s, demo.data?.session)}</span>
                    <span className="font-mono text-xs text-muted-foreground">{s.id}</span>
                  </Link>
                </TableCell>
                <TableCell>{s.status && <Badge variant="outline">{s.status}</Badge>}</TableCell>
                <TableCell className="text-right tabular-nums">{s.events}</TableCell>
                <TableCell className="text-right tabular-nums">{s.derived}</TableCell>
                <TableCell className="text-right tabular-nums">{s.turns}</TableCell>
                <TableCell className="text-right tabular-nums">{s.nodes}</TableCell>
                <TableCell className="text-muted-foreground">{since(s.created_at)}</TableCell>
                <TableCell className="text-right">
                  <div className="flex justify-end gap-1">
                    <Link href={`/s/${enc(s.id)}/graph`} className={buttonVariants({ variant: "outline", size: "sm" })}>
                      Open
                    </Link>
                    <DeleteSession s={s} onDone={reload} />
                  </div>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      )}
      <NewSessionDialog open={open} onOpenChange={setOpen} />
    </>
  );
}
