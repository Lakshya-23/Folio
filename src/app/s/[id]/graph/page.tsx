import { GraphSection } from "@/components/session/graph";

export default async function Page({ params }: PageProps<"/s/[id]/graph">) {
  const { id } = await params;
  return <GraphSection session={decodeURIComponent(id)} />;
}
