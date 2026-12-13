"use client";

import Link from "next/link";
import { usePathname } from "next/navigation";
import { useEffect } from "react";
import { toast } from "sonner";
import {
  RiBookOpenLine,
  RiFileList3Line,
  RiFileTextLine,
  RiFunctionLine,
  RiPulseLine,
  RiScales3Line,
  type RemixiconComponentType,
} from "@remixicon/react";

import { rememberSession } from "@/components/app-shell";
import { useLiveEvents, useLiveRefresh } from "@/components/live";
import { PageHeader } from "@/components/page-header";
import { Button } from "@/components/ui/button";
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle } from "@/components/ui/empty";
import { enc, post, useResource } from "@/lib/api";
import { labelColor } from "@/lib/folio";
import { SESSION_SECTIONS, sectionOf, sessionName } from "@/lib/sections";

type Info = {
  session: { id: string; title?: string; status?: string; mode?: string };
  counts: { label: string; n: number }[];
  runs: { kind: string | null; metrics: Record<string, unknown> | null }[];
};

/** What a session holds, in the order the data flows. */
const SHOWN: [string, string, RemixiconComponentType][] = [
  ["Event", "events", RiFileList3Line],
  ["Fact", "facts", RiFileTextLine],
  ["Derived", "derived values", RiFunctionLine],
  ["Rule", "rules", RiScales3Line],
  ["Doc", "documents", RiBookOpenLine],
  ["Turn", "agent turns", RiPulseLine],
];

export function SessionHeader({ session }: { session: string }) {
  const path = usePathname();
  const { data, error, reload } = useResource<Info>(`/v1/sessions/${enc(session)}`);
  const demo = useResource<{ session: string | null }>("/v1/demo");
  useEffect(() => {
    if (data) rememberSession(session);
  }, [data, session]);
  useLiveRefresh(reload, ["session", "plan", "verdict", "stopped", "reset", "ingested", "facts", "rule", "turn"], session, 1500);
  // The demo replay creates its session when the job ends.
  useLiveEvents(
    (e) => {
      if (e.kind === "job" && e.data.kind === "demo" && e.data.status === "done") reload();
    },
    ["job"],
  );
  if (error?.includes("no such session")) {
    const isDemo = demo.data?.session === session;
    return (
      <Empty className="border">
        <EmptyHeader>
          <EmptyTitle>{isDemo ? "The demo is not loaded in this store yet" : `There is no session called ${session}`}</EmptyTitle>
          <EmptyDescription>
            {isDemo
              ? "Loading replays the recorded demo: no API key and no model calls needed. It takes about 15 seconds."
              : "Create it to start adding events, rules and agent runs."}
          </EmptyDescription>
        </EmptyHeader>
        <EmptyContent>
          <Button
            onClick={async () => {
              try {
                if (isDemo) {
                  await post("/v1/demo");
                  toast.message("Loading the demo. This page fills in when it is done.");
                } else {
                  await post("/v1/sessions", { id: session });
                  reload();
                }
              } catch (e) {
                toast.error((e as Error).message);
              }
            }}
          >
            {isDemo ? "Load the demo" : `Create session ${session}`}
          </Button>
        </EmptyContent>
      </Empty>
    );
  }
  const n = new Map((data?.counts ?? []).map((c) => [c.label, c.n]));
  const section = sectionOf(path.match(/^\/s\/[^/]+\/([^/?]+)/)?.[1] ?? "") ?? SESSION_SECTIONS[0];
  const row = { id: session, title: data?.session.title };
  return (
    <div className="flex flex-col gap-4 border-b pb-5">
      <PageHeader icon={section.icon} title={section.label} description={section.description} />
      {data && (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2 text-sm">
          <span className="text-muted-foreground">Session</span>
          <Link
            href="/sessions"
            className="max-w-full truncate font-medium underline-offset-4 hover:underline"
            title={data.session.title ?? session}
          >
            {sessionName(row, demo.data?.session)}
          </Link>
          <ul className="flex flex-wrap gap-1.5" aria-label="What this session holds">
            {SHOWN.filter(([label]) => (n.get(label) ?? 0) > 0).map(([label, name, Icon]) => (
              <li key={label} className="flex items-center gap-1.5 rounded-md border px-2 py-0.5 text-xs">
                <Icon className="size-3.5" style={{ color: labelColor(label) }} />
                <span className="font-semibold tabular-nums">{(n.get(label) ?? 0).toLocaleString()}</span>
                <span className="text-muted-foreground">{name}</span>
              </li>
            ))}
            {SHOWN.every(([label]) => !n.get(label)) && <li className="text-muted-foreground">Empty so far</li>}
          </ul>
        </div>
      )}
    </div>
  );
}
