"use client";

import { RiLoader4Line } from "@remixicon/react";

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Progress } from "@/components/ui/progress";
import type { Job } from "@/lib/api";

/** Inline progress / error for a job started from this page. */
export function JobStatus({ job }: { job: Job | null }) {
  if (!job) return null;
  if (job.status === "failed")
    return (
      <Alert variant="destructive">
        <AlertTitle>{job.title} failed</AlertTitle>
        <AlertDescription className="break-words">{job.error}</AlertDescription>
      </Alert>
    );
  if (job.status === "cancelled") return <p className="text-sm text-muted-foreground">{job.title}: cancelled.</p>;
  if (job.status !== "running") return null;
  const p = (job.progress ?? {}) as { batch?: number; of?: number; data?: { batch?: number; of?: number } };
  const batch = p.batch ?? p.data?.batch;
  const of = p.of ?? p.data?.of;
  return (
    <div className="flex flex-col gap-2 rounded-xl border bg-muted/40 p-3">
      <div className="flex items-center gap-2 text-sm">
        <RiLoader4Line className="size-4 animate-spin text-primary motion-reduce:animate-none" />
        <span className="truncate">{job.logs.at(-1)?.slice(9) ?? `${job.title}…`}</span>
      </div>
      {typeof batch === "number" && typeof of === "number" && of > 0 && <Progress value={(100 * batch) / of} />}
    </div>
  );
}
