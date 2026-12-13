import { MemorySection } from "@/components/session/memory";

export default async function Page({ params }: PageProps<"/s/[id]/memory">) {
  const { id } = await params;
  return <MemorySection session={decodeURIComponent(id)} />;
}
