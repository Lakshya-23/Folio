import { AgentSection } from "@/components/session/agent";

export default async function Page({ params }: PageProps<"/s/[id]/agent">) {
  const { id } = await params;
  return <AgentSection session={decodeURIComponent(id)} />;
}
