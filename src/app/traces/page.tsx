import type { Metadata } from "next";

import { RiTimerLine } from "@remixicon/react";

import { PageHeader } from "@/components/page-header";
import { TracesView } from "@/components/traces-view";

export const metadata: Metadata = { title: "Traces · Folio" };

export default function TracesPage() {
  return (
    <>
      <PageHeader icon={RiTimerLine}
        title="Traces"
        description="Folio records each step it takes (model calls, recalls, recomputes, prompt builds) as an OpenTelemetry span, to a local file and to LangSmith when its key is set. Pick a trace on the left to see its steps on a timeline."
      />
      <TracesView />
    </>
  );
}
