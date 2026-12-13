"use client";

import { CompileAndRecall } from "@/components/session/context";
import { ExportSection } from "@/components/session/export";
import { QuerySection } from "@/components/session/query";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { useUrlTab } from "@/hooks/use-url-tab";

const TABS = ["query", "recall", "export"] as const;

/** Look inside the store: Cypher, the recall and compile tools, and exports. */
export function InspectSection({ session }: { session: string }) {
  const [tab, setTab] = useUrlTab(TABS, "query");
  return (
    <Tabs value={tab} onValueChange={(v) => setTab(String(v))} className="flex flex-col gap-6">
      <TabsList>
        <TabsTrigger value="query">Cypher query</TabsTrigger>
        <TabsTrigger value="recall">Search and prompt</TabsTrigger>
        <TabsTrigger value="export">Export</TabsTrigger>
      </TabsList>
      <TabsContent value="query">
        <QuerySection session={session} />
      </TabsContent>
      <TabsContent value="recall">
        <CompileAndRecall session={session} />
      </TabsContent>
      <TabsContent value="export">
        <ExportSection session={session} />
      </TabsContent>
    </Tabs>
  );
}
