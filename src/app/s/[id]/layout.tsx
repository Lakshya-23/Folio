import { SessionHeader } from "@/components/session/session-header";

export default async function SessionLayout({ children, params }: LayoutProps<"/s/[id]">) {
  const { id } = await params;
  return (
    <>
      <SessionHeader session={decodeURIComponent(id)} />
      {children}
    </>
  );
}
