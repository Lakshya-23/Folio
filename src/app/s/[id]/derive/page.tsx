import { DeriveSection } from "@/components/session/derive";

export default async function Page({ params }: PageProps<"/s/[id]/derive">) {
  const { id } = await params;
  return <DeriveSection session={decodeURIComponent(id)} />;
}
