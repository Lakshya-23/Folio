"use client";

import Link from "next/link";
import { useState } from "react";
import { toast } from "sonner";
import { RiDatabase2Line, RiFileCodeLine, RiPlayCircleLine } from "@remixicon/react";

import { Button, buttonVariants } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { enc, post } from "@/lib/api";

export function ExportSection({ session }: { session: string }) {
  const [replay, setReplay] = useState<string | null>(null);
  return (
    <div className="grid gap-6 md:grid-cols-3">
      <Card>
        <CardHeader>
          <CardTitle>Session as JSON</CardTitle>
          <CardDescription>
            Graph, turns, prompts and derivations.
          </CardDescription>
        </CardHeader>
        <CardContent>
          <a className={buttonVariants()} href={`/v1/sessions/${enc(session)}/export`} download={`${session}.json`}>
            <RiFileCodeLine data-icon="inline-start" /> Download JSON
          </a>
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>Session as a Relate file</CardTitle>
          <CardDescription>
            A single-file store: <code>relate -d {session}.rl</code>
          </CardDescription>
        </CardHeader>
        <CardContent>
          <a className={buttonVariants({ variant: "outline" })} href={`/v1/sessions/${enc(session)}/export.rl`} download={`${session}.rl`}>
            <RiDatabase2Line data-icon="inline-start" /> Download .rl
          </a>
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>Replay</CardTitle>
          <CardDescription>
            Step through each turn in the replay view.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-wrap gap-2">
          <Button
            variant="outline"
            onClick={async () => {
              try {
                const r = await post<{ replay: string }>(`/v1/sessions/${enc(session)}/publish`);
                setReplay(r.replay);
                toast.success("Saved for replay");
              } catch (e) {
                toast.error((e as Error).message);
              }
            }}
          >
            <RiPlayCircleLine data-icon="inline-start" /> Save for replay
          </Button>
          {replay && (
            <Link className={buttonVariants({ variant: "ghost" })} href={replay}>
              Open replay
            </Link>
          )}
        </CardContent>
      </Card>
    </div>
  );
}
