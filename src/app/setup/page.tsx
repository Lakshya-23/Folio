"use client";

import { RiSettings3Line } from "@remixicon/react";

import { PageHeader } from "@/components/page-header";
import { ConnectPanel } from "@/components/setup/connect-panel";
import { SettingsPanel } from "@/components/setup/settings-panel";
import { StatusPanel } from "@/components/setup/status-panel";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { useUrlTab } from "@/hooks/use-url-tab";

const TABS = ["status", "settings", "claude-code"] as const;

export default function SetupPage() {
  const [tab, setTab] = useUrlTab(TABS, "status");
  return (
    <>
      <PageHeader icon={RiSettings3Line}
        title="Setup"
        description="Everything needed for live runs: which model keys were found, which model does each job, rate limits, and how to use Folio as memory from Claude Code. The demo needs none of it."
      />
      <Tabs value={tab} onValueChange={(v) => setTab(String(v))} className="flex flex-col gap-6">
        <TabsList>
          <TabsTrigger value="status">Keys and status</TabsTrigger>
          <TabsTrigger value="settings">Models and limits</TabsTrigger>
          <TabsTrigger value="claude-code">Use from Claude Code</TabsTrigger>
        </TabsList>
        <TabsContent value="status" className="flex flex-col gap-6">
          <StatusPanel />
        </TabsContent>
        <TabsContent value="settings" className="flex flex-col gap-6">
          <SettingsPanel />
        </TabsContent>
        <TabsContent value="claude-code" className="flex flex-col gap-6">
          <ConnectPanel />
        </TabsContent>
      </Tabs>
    </>
  );
}
