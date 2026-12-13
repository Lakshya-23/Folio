"use client";

// One live connection for the whole app: backend health, the /v1/stream event feed, running jobs, and
// rate-limit state. Pages subscribe with `useLiveEvents`.
import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import { toast } from "sonner";

import { type Job, type LiveEvent, type RateEvent, api } from "@/lib/api";

const KINDS = [
  "job", "ratelimit", "derived", "rule", "facts", "ingested", "progress", "reset", "session", "config", "corpus",
  "stopped", "plan", "strategy", "subagent_start", "subagent_done", "turn", "tool", "fold", "recall",
  "read_skipped", "giveup", "verify", "verdict", "resume",
];

type Live = {
  up: boolean;
  checked: boolean;
  jobs: Job[];
  rate: Record<string, RateEvent>;
  subscribe: (fn: (e: LiveEvent) => void) => () => void;
};

const Ctx = createContext<Live>({ up: false, checked: false, jobs: [], rate: {}, subscribe: () => () => {} });

export function useLive() {
  return useContext(Ctx);
}

/** Call `fn` for live events (optionally only of `kinds` and of `session`). */
export function useLiveEvents(fn: (e: LiveEvent) => void, kinds?: string[], session?: string | null) {
  const { subscribe } = useLive();
  const ref = useRef(fn);
  useEffect(() => {
    ref.current = fn;
  });
  const key = kinds?.join(",") ?? "";
  useEffect(
    () =>
      subscribe((e) => {
        if (key && !key.split(",").includes(e.kind)) return;
        if (session !== undefined && e.session !== session) return;
        ref.current(e);
      }),
    [subscribe, key, session],
  );
}

export function LiveProvider({ children }: { children: React.ReactNode }) {
  const [up, setUp] = useState(false);
  const [checked, setChecked] = useState(false);
  const [jobs, setJobs] = useState<Job[]>([]);
  const [rate, setRate] = useState<Record<string, RateEvent>>({});
  const subs = useRef(new Set<(e: LiveEvent) => void>());
  const jobsRef = useRef<Job[]>([]);

  const subscribe = useCallback((fn: (e: LiveEvent) => void) => {
    subs.current.add(fn);
    return () => {
      subs.current.delete(fn);
    };
  }, []);

  // Health: poll until the API answers (the first `cargo run --release` takes minutes), then keep checking.
  useEffect(() => {
    let alive = true;
    const check = () =>
      fetch("/v1/health", { cache: "no-store" })
        .then((r) => (r.ok ? r.json() : Promise.reject()))
        .then(
          () => alive && (setUp(true), setChecked(true)),
          () => alive && (setUp(false), setChecked(true)),
        );
    check();
    const t = setInterval(check, 3000);
    return () => {
      alive = false;
      clearInterval(t);
    };
  }, []);

  // Event feed and job list while the API is up.
  useEffect(() => {
    if (!up) return;
    api<Job[]>("/v1/jobs").then(
      (list) => {
        jobsRef.current = list;
        setJobs(list);
      },
      () => {},
    );
    const es = new EventSource("/v1/stream");
    const onEvent = (m: MessageEvent) => {
      let e: LiveEvent;
      try {
        e = JSON.parse(m.data) as LiveEvent;
      } catch {
        return;
      }
      if (e.kind === "job") {
        const j = e.data as Partial<Job> & { id: string; log?: string };
        const old = jobsRef.current.find((x) => x.id === j.id);
        let next: Job | null = null;
        if (j.title !== undefined) next = { ...(j as Job), logs: j.logs?.length ? j.logs : (old?.logs ?? []) };
        else if (old)
          next = {
            ...old,
            status: j.status ?? old.status,
            progress: j.progress ?? old.progress,
            logs: j.log ? [...old.logs.slice(-200), j.log] : old.logs,
          };
        if (next) {
          if (old?.status === "running" && next.status === "done") toast.success(`${next.title}: finished`);
          if (old?.status === "running" && next.status === "failed")
            toast.error(`${next.title}: failed`, { description: next.error ?? undefined });
          const merged = next;
          jobsRef.current = [merged, ...jobsRef.current.filter((x) => x.id !== j.id)].slice(0, 100);
          setJobs(jobsRef.current);
        }
      } else if (e.kind === "ratelimit") {
        const r = e.data as unknown as RateEvent;
        setRate((prev) => ({ ...prev, [r.model]: r }));
      } else if (e.kind === "config") {
        toast.message(String(e.data.reason ?? "settings changed"));
      }
      for (const fn of subs.current) fn(e);
    };
    for (const k of KINDS) es.addEventListener(k, onEvent as EventListener);
    return () => es.close();
  }, [up]);

  return <Ctx.Provider value={{ up, checked, jobs, rate, subscribe }}>{children}</Ctx.Provider>;
}

/** Re-run `reload` (debounced) when live events of `kinds` arrive for `session`. */
export function useLiveRefresh(reload: () => void, kinds: string[], session?: string | null, ms = 700) {
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const fn = useRef(reload);
  useEffect(() => {
    fn.current = reload;
  });
  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current);
    },
    [],
  );
  useLiveEvents(
    () => {
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => fn.current(), ms);
    },
    kinds,
    session,
  );
}

/** The live state of one job (null until it is known). */
export function useJob(id: string | null): Job | null {
  const { jobs } = useLive();
  return (id && jobs.find((j) => j.id === id)) || null;
}
