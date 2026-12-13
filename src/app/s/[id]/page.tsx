import { redirect } from "next/navigation";

export default async function SessionIndex({ params }: PageProps<"/s/[id]">) {
  const { id } = await params;
  redirect(`/s/${id}/graph`);
}
