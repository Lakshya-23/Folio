import type { Metadata } from "next";
import { notFound } from "next/navigation";

import { ReplayView } from "@/components/replay-view";
import { Badge } from "@/components/ui/badge";
import { loadSession } from "@/lib/data";

// Replays a session saved from its Export page (`public/sessions/<id>.json`), read at request time.

export async function generateMetadata({ params }: PageProps<"/replay/[session]">): Promise<Metadata> {
  const { session } = await params;
  return { title: `Replay ${session} · Folio` };
}

export default async function ReplayPage({ params }: PageProps<"/replay/[session]">) {
  const { session } = await params;
  const data = await loadSession(session);
  if (!data) notFound();
  return (
    <>
      <div className="flex flex-col gap-1">
        <div className="flex items-center gap-2">
          <h1 className="font-heading text-2xl font-semibold">{String(data.session?.title ?? session)}</h1>
          {typeof data.session?.status === "string" && <Badge variant="outline">{data.session.status}</Badge>}
        </div>
        <p className="font-mono text-sm text-muted-foreground">
          {session}, exported {data.exported_at.slice(0, 16).replace("T", " ")}
        </p>
      </div>
      <ReplayView data={data} />
    </>
  );
}
