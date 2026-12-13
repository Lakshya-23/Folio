import { InspectSection } from "@/components/session/inspect";

export default async function Page({ params }: PageProps<"/s/[id]/inspect">) {
  const { id } = await params;
  return <InspectSection session={decodeURIComponent(id)} />;
}
