"use client";

import Link from "next/link";
import { usePathname, useRouter } from "next/navigation";
import { Fragment, useEffect, useState, useSyncExternalStore } from "react";
import {
  RiAddLine,
  RiCheckLine,
  RiDatabase2Line,
  RiExpandUpDownLine,
  RiListCheck3,
  RiLoader4Line,
  RiNodeTree,
  RiPlayLine,
  RiStackLine,
  RiTimerLine,
  type RemixiconComponentType,
} from "@remixicon/react";

import { NewSessionDialog } from "@/components/new-session-dialog";
import { useLive } from "@/components/live";
import { Badge } from "@/components/ui/badge";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from "@/components/ui/breadcrumb";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Progress } from "@/components/ui/progress";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Separator } from "@/components/ui/separator";
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle, SheetTrigger } from "@/components/ui/sheet";
import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarHeader,
  SidebarInset,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarProvider,
  SidebarRail,
  SidebarTrigger,
} from "@/components/ui/sidebar";
import { Toaster } from "@/components/ui/sonner";
import { type Job, type SessionRow, enc, post, useResource } from "@/lib/api";
import { SESSION_SECTIONS, START_PAGES, SYSTEM_PAGES, sessionName } from "@/lib/sections";

// ----- current session (URL first, then the last one opened) -------------------------------------

const LAST_KEY = "folio.session";
const listeners = new Set<() => void>();
function subscribeLast(fn: () => void) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}
export function rememberSession(id: string) {
  if (localStorage.getItem(LAST_KEY) === id) return;
  localStorage.setItem(LAST_KEY, id);
  for (const fn of listeners) fn();
}
export function forgetSession(id: string) {
  if (localStorage.getItem(LAST_KEY) !== id) return;
  localStorage.removeItem(LAST_KEY);
  for (const fn of listeners) fn();
}

/** The session the sidebar shows: the one in the URL, else the last one opened, else the demo, else the newest. */
function useCurrentSession(sessions: SessionRow[] | undefined, demoId: string | null): string | null {
  const path = usePathname();
  const last = useSyncExternalStore(
    subscribeLast,
    () => localStorage.getItem(LAST_KEY),
    () => null,
  );
  const m = path.match(/^\/s\/([^/]+)/);
  if (m) return decodeURIComponent(m[1]);
  if (last && (!sessions || sessions.some((s) => s.id === last))) return last;
  return demoId ?? sessions?.[0]?.id ?? null;
}

// ----- pieces --------------------------------------------------------------------------------------

function StartingScreen() {
  return (
    <div className="flex min-h-screen items-center justify-center p-6">
      <div className="flex max-w-md flex-col gap-4">
        <div className="flex items-center gap-3">
          <RiLoader4Line className="size-6 animate-spin text-primary motion-reduce:animate-none" />
          <h1 className="font-heading text-2xl font-semibold">Starting backend…</h1>
        </div>
        <p className="leading-relaxed text-muted-foreground">
          The website is up and is waiting for the Folio server. The first start compiles the Rust server, which
          takes a few minutes; later starts take seconds. This page continues by itself when the server is ready.
        </p>
        <p className="text-sm leading-relaxed text-muted-foreground">
          Progress shows in the terminal where you ran <code className="rounded bg-muted px-1">npm run dev</code>, in
          the lines starting with <code className="rounded bg-muted px-1">[api]</code>.
        </p>
      </div>
    </div>
  );
}

/** The demo session's id, when the working store holds it. */
function useDemoId(sessions: SessionRow[] | undefined): string | null {
  const { data } = useResource<{ session: string | null }>("/v1/demo");
  const id = data?.session ?? null;
  return id && sessions?.some((s) => s.id === id) ? id : null;
}

const ACTIVE =
  "data-active:bg-primary/10 data-active:text-primary data-active:font-medium focus-visible:ring-primary/40";

function NavItems({ items }: { items: { href: string; label: string; icon: RemixiconComponentType }[] }) {
  const path = usePathname();
  return (
    <SidebarMenu>
      {items.map((g) => (
        <SidebarMenuItem key={g.href}>
          <SidebarMenuButton
            isActive={g.href === "/" ? path === "/" : path === g.href || path.startsWith(`${g.href}/`)}
            tooltip={g.label}
            className={ACTIVE}
            render={<Link href={g.href} />}
          >
            <g.icon />
            <span>{g.label}</span>
          </SidebarMenuButton>
        </SidebarMenuItem>
      ))}
    </SidebarMenu>
  );
}

/** Picks which session the "Explore a session" pages show. */
function SessionPicker({
  current,
  sessions,
  demoId,
  reload,
  onNew,
}: {
  current: string | null;
  sessions: SessionRow[] | undefined;
  demoId: string | null;
  reload: () => void;
  onNew: () => void;
}) {
  const router = useRouter();
  const path = usePathname();
  const row = sessions?.find((s) => s.id === current);
  // Switching keeps the page you are on (Graph stays Graph).
  const slug = path.match(/^\/s\/[^/]+\/([^/?]+)/)?.[1] ?? "graph";
  return (
    <DropdownMenu onOpenChange={(o) => o && reload()}>
      <DropdownMenuTrigger
        render={
          <SidebarMenuButton
            variant="outline"
            className="h-auto py-2 data-[popup-open]:bg-sidebar-accent"
            tooltip="Pick a session"
          >
            <RiDatabase2Line className="text-primary" />
            <div className="grid flex-1 text-left leading-tight">
              <span className="truncate text-sm font-medium">{row ? sessionName(row, demoId) : "Pick a session"}</span>
              {row && (
                <span className="truncate text-xs text-muted-foreground">
                  {row.events ? `${row.events} events, ` : ""}
                  {row.derived ? `${row.derived} derived, ` : ""}
                  {row.turns} agent turns
                </span>
              )}
            </div>
            <RiExpandUpDownLine className="ml-auto text-muted-foreground" />
          </SidebarMenuButton>
        }
      />
      <DropdownMenuContent className="w-72" align="start">
        <DropdownMenuGroup>
          <DropdownMenuLabel>Sessions in this store</DropdownMenuLabel>
          {(sessions ?? []).slice(0, 12).map((s) => (
            <DropdownMenuItem key={s.id} onClick={() => router.push(`/s/${enc(s.id)}/${slug}`)}>
              <div className="flex min-w-0 flex-col">
                <span className="truncate">{sessionName(s, demoId)}</span>
                <span className="truncate font-mono text-xs text-muted-foreground">{s.id}</span>
              </div>
              {s.id === current && <RiCheckLine className="ml-auto text-primary" />}
            </DropdownMenuItem>
          ))}
          {sessions?.length === 0 && <DropdownMenuItem disabled>No sessions yet</DropdownMenuItem>}
        </DropdownMenuGroup>
        <DropdownMenuSeparator />
        <DropdownMenuItem onClick={onNew}>
          <RiAddLine /> New session
        </DropdownMenuItem>
        <DropdownMenuItem onClick={() => router.push("/sessions")}>
          <RiListCheck3 /> All sessions
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function AppSidebar() {
  const { data: sessions, reload } = useResource<SessionRow[]>("/v1/sessions");
  const { jobs } = useLive();
  const finished = jobs.filter((j) => j.status !== "running").length;
  // A finished job (demo, ingest) may have created a session.
  const [seen, setSeen] = useState(finished);
  if (finished !== seen) {
    setSeen(finished);
    reload();
  }
  const demoId = useDemoId(sessions);
  const session = useCurrentSession(sessions, demoId);
  const [open, setOpen] = useState(false);
  return (
    <Sidebar collapsible="icon">
      <SidebarHeader>
        <SidebarMenu>
          <SidebarMenuItem>
            <SidebarMenuButton size="lg" render={<Link href="/" />} tooltip="Folio">
              <div className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-primary text-primary-foreground">
                <RiNodeTree className="size-4" />
              </div>
              <div className="grid flex-1 text-left leading-tight">
                <span className="truncate font-heading text-base font-semibold">Folio</span>
                <span className="truncate text-xs text-muted-foreground">Context graph for AI agents</span>
              </div>
            </SidebarMenuButton>
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarHeader>
      <SidebarContent>
        <SidebarGroup>
          <SidebarGroupLabel>Start here</SidebarGroupLabel>
          <SidebarGroupContent>
            <NavItems items={START_PAGES} />
          </SidebarGroupContent>
        </SidebarGroup>
        <SidebarGroup>
          <SidebarGroupLabel>Explore a session</SidebarGroupLabel>
          <SidebarGroupContent className="flex flex-col gap-1">
            <SidebarMenu>
              <SidebarMenuItem>
                <SessionPicker
                  current={session}
                  sessions={sessions}
                  demoId={demoId}
                  reload={reload}
                  onNew={() => setOpen(true)}
                />
              </SidebarMenuItem>
            </SidebarMenu>
            {session ? (
              <NavItems
                items={SESSION_SECTIONS.map((s) => ({
                  href: `/s/${enc(session)}/${s.slug}`,
                  label: s.label,
                  icon: s.icon,
                }))}
              />
            ) : (
              sessions && (
                <SidebarMenu>
                  <SidebarMenuItem>
                    <SidebarMenuButton tooltip="Load the demo" render={<Link href="/" />}>
                      <RiPlayLine />
                      <span>Load the demo</span>
                    </SidebarMenuButton>
                  </SidebarMenuItem>
                </SidebarMenu>
              )
            )}
          </SidebarGroupContent>
        </SidebarGroup>
        <SidebarGroup>
          <SidebarGroupLabel>System</SidebarGroupLabel>
          <SidebarGroupContent>
            <NavItems items={SYSTEM_PAGES} />
          </SidebarGroupContent>
        </SidebarGroup>
      </SidebarContent>
      <SidebarFooter>
        <p className="px-2 pb-1 text-xs leading-relaxed text-muted-foreground group-data-[collapsible=icon]:hidden">
          Built with Relate. Everything is stored in one Relate file.
        </p>
      </SidebarFooter>
      <SidebarRail />
      <NewSessionDialog open={open} onOpenChange={setOpen} />
    </Sidebar>
  );
}

/** Where you are: the page, and on session pages the session too. */
function Trail() {
  const path = usePathname();
  const { data: sessions } = useResource<SessionRow[]>("/v1/sessions");
  const demoId = useDemoId(sessions);
  const m = path.match(/^\/s\/([^/]+)(?:\/([^/?]+))?/);
  let crumbs: { label: string; href?: string }[];
  if (m) {
    const id = decodeURIComponent(m[1]);
    const row = sessions?.find((s) => s.id === id);
    crumbs = [
      { label: "Session", href: "/sessions" },
      { label: row ? sessionName(row, demoId) : id, href: `/s/${enc(id)}/graph` },
      { label: SESSION_SECTIONS.find((s) => s.slug === m[2])?.label ?? "" },
    ];
  } else {
    const page = [...START_PAGES, ...SYSTEM_PAGES].find((p) => (p.href === "/" ? path === "/" : path.startsWith(p.href)));
    crumbs = [{ label: page?.label ?? "" }];
  }
  return (
    <Breadcrumb className="min-w-0">
      <BreadcrumbList className="flex-nowrap">
        {crumbs
          .filter((c) => c.label)
          .map((c, i, all) => (
            <Fragment key={i}>
              {i > 0 && <BreadcrumbSeparator />}
              <BreadcrumbItem className={i === 1 && all.length > 2 ? "min-w-0 max-w-[24rem]" : ""}>
                {i < all.length - 1 && c.href ? (
                  <BreadcrumbLink render={<Link href={c.href} />} className="truncate">
                    {c.label}
                  </BreadcrumbLink>
                ) : (
                  <BreadcrumbPage className="truncate">{c.label}</BreadcrumbPage>
                )}
              </BreadcrumbItem>
            </Fragment>
          ))}
      </BreadcrumbList>
    </Breadcrumb>
  );
}

/** "Rate limited on gemini-…, retrying in Ns" while any model is backing off or throttled. */
function RateIndicator() {
  const { rate } = useLive();
  const [now, setNow] = useState(() => Date.now());
  const waiting = Object.values(rate).filter(
    (r) => (r.state === "backoff" || r.state === "throttle") && r.retry_at_ms > now,
  );
  const failed = Object.values(rate).filter((r) => r.state === "failed" && now - r.retry_at_ms < 60_000);
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, []);
  if (waiting.length === 0 && failed.length === 0) return null;
  const r = waiting[0];
  if (!r) {
    return (
      <Badge variant="destructive" title={failed[0].message ?? undefined}>
        {failed[0].model}: gave up after {failed[0].attempt} retries
      </Badge>
    );
  }
  const secs = Math.max(1, Math.ceil((r.retry_at_ms - now) / 1000));
  return (
    <Badge variant={r.state === "backoff" ? "destructive" : "secondary"} className="gap-1.5">
      <RiTimerLine className="size-3.5" />
      {r.state === "backoff"
        ? `Rate limited on ${r.model.split("/").pop()}, retrying in ${secs}s (attempt ${r.attempt})`
        : `Waiting for a free request slot on ${r.model.split("/").pop()}: ${secs}s`}
    </Badge>
  );
}

function JobRow({ j }: { j: Job }) {
  const [open, setOpen] = useState(false);
  const p = j.progress as { data?: { index?: number }; batch?: number; of?: number } | null;
  return (
    <div className="flex flex-col gap-2 rounded-xl border p-3">
      <div className="flex items-start gap-2">
        <div className="flex min-w-0 flex-1 flex-col">
          <span className="truncate text-sm font-medium">{j.title}</span>
          <span className="text-xs text-muted-foreground">
            {j.kind}
            {j.session ? ` on ${j.session}` : ""}
          </span>
        </div>
        <Badge
          variant={j.status === "failed" ? "destructive" : j.status === "running" ? "default" : "secondary"}
        >
          {j.status}
        </Badge>
      </div>
      {j.status === "running" && typeof p?.batch === "number" && typeof p?.of === "number" && (
        <Progress value={(100 * p.batch) / Math.max(1, p.of)} />
      )}
      {j.error && <p className="text-xs text-destructive">{j.error}</p>}
      {j.logs.length > 0 && (
        <button className="text-left text-xs text-muted-foreground hover:text-foreground" onClick={() => setOpen(!open)}>
          {open ? "Hide log" : j.logs.at(-1)}
        </button>
      )}
      {open && (
        <pre className="max-h-48 overflow-auto rounded-lg bg-muted p-2 text-xs whitespace-pre-wrap">
          {j.logs.join("\n")}
        </pre>
      )}
      {j.status === "running" && (
        <Button variant="outline" size="sm" className="self-start" onClick={() => post(`/v1/jobs/${j.id}/cancel`)}>
          Cancel
        </Button>
      )}
    </div>
  );
}

function JobsDrawer() {
  const { jobs } = useLive();
  const running = jobs.filter((j) => j.status === "running").length;
  return (
    <Sheet>
      <SheetTrigger render={<Button variant="outline" size="sm" />}>
        {running > 0 ? (
          <RiLoader4Line className="animate-spin motion-reduce:animate-none" data-icon="inline-start" />
        ) : (
          <RiStackLine data-icon="inline-start" />
        )}
        Jobs
        {running > 0 && <Badge className="ml-1">{running}</Badge>}
      </SheetTrigger>
      <SheetContent className="flex flex-col gap-0 sm:max-w-md">
        <SheetHeader>
          <SheetTitle>Jobs</SheetTitle>
          <SheetDescription>
            Long actions (demo replay, ingest, agent runs) run in the background. You can leave the page; they keep
            going.
          </SheetDescription>
        </SheetHeader>
        <ScrollArea className="min-h-0 flex-1 px-4 pb-4">
          <div className="flex flex-col gap-2">
            {jobs.length === 0 && <p className="text-sm text-muted-foreground">Nothing has run yet.</p>}
            {jobs.map((j) => (
              <JobRow key={j.id} j={j} />
            ))}
          </div>
        </ScrollArea>
      </SheetContent>
    </Sheet>
  );
}

export function AppShell({ children }: { children: React.ReactNode }) {
  const { up, checked } = useLive();
  const [wasUp, setWasUp] = useState(false);
  if (up && !wasUp) setWasUp(true);
  if (!checked) return null;
  if (!up && !wasUp) return <StartingScreen />;
  return (
    <SidebarProvider>
      <AppSidebar />
      <SidebarInset>
        <header className="sticky top-0 z-20 flex h-14 items-center gap-3 border-b bg-background/85 px-4 backdrop-blur">
          <SidebarTrigger />
          <Separator orientation="vertical" className="h-5 self-center" />
          <Trail />
          <div className="ml-auto flex shrink-0 items-center gap-2">
            {!up && <Badge variant="destructive">Lost the Folio server, retrying…</Badge>}
            <RateIndicator />
            <JobsDrawer />
          </div>
        </header>
        <main className="mx-auto flex w-full max-w-6xl flex-1 flex-col gap-6 px-4 py-8 md:px-8">{children}</main>
      </SidebarInset>
      <Toaster richColors closeButton />
    </SidebarProvider>
  );
}
