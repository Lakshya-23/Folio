"use client";

// Client side of the Folio API. Every call goes to /v1/* on this Next server, which proxies to `folio serve`.
import { useEffect, useState } from "react";

export class ApiError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

export async function api<T = unknown>(path: string, init?: RequestInit): Promise<T> {
  let r: Response;
  try {
    r = await fetch(path, init);
  } catch {
    throw new ApiError(0, "The Folio server is not reachable. Is `npm run dev` still running?");
  }
  const text = await r.text();
  let body: unknown = null;
  try {
    body = text ? JSON.parse(text) : null;
  } catch {
    body = text;
  }
  if (!r.ok) {
    const msg =
      body && typeof body === "object" && "error" in body
        ? String((body as { error: unknown }).error)
        : r.status === 500 && !text
          ? "The Folio server is not reachable (it may still be starting)."
          : text || r.statusText;
    throw new ApiError(r.status, msg);
  }
  return body as T;
}

const json = (method: string, body?: unknown): RequestInit => ({
  method,
  headers: { "content-type": "application/json" },
  body: body === undefined ? undefined : JSON.stringify(body),
});

export const post = <T = unknown>(path: string, body?: unknown) => api<T>(path, json("POST", body ?? {}));
export const put = <T = unknown>(path: string, body?: unknown) => api<T>(path, json("PUT", body));
export const del = <T = unknown>(path: string) => api<T>(path, { method: "DELETE" });

export const enc = encodeURIComponent;

/** A GET resource. `reload()` refetches; `key` changes refetch too. */
export function useResource<T>(path: string | null) {
  const [state, setState] = useState<{ path: string | null; data?: T; error?: string }>({ path: null });
  const [version, setVersion] = useState(0);
  useEffect(() => {
    if (!path) return;
    let live = true;
    api<T>(path).then(
      (data) => live && setState({ path, data }),
      (e: Error) => live && setState((s) => ({ path, data: s.path === path ? s.data : undefined, error: e.message })),
    );
    return () => {
      live = false;
    };
  }, [path, version]);
  const current = state.path === path;
  return {
    data: current ? state.data : undefined,
    error: current ? state.error : undefined,
    loading: !!path && (!current || (state.data === undefined && state.error === undefined)),
    reload: () => setVersion((v) => v + 1),
  };
}

// ----- shared types ------------------------------------------------------------------------------

export type Job = {
  id: string;
  kind: string;
  session: string | null;
  title: string;
  status: "running" | "done" | "failed" | "cancelled";
  created_at: string;
  finished_at: string | null;
  progress: Record<string, unknown> | null;
  logs: string[];
  result: unknown;
  error: string | null;
};

export type LiveEvent = { kind: string; session: string | null; data: Record<string, unknown>; at: string };

export type RateEvent = {
  model: string;
  state: "throttle" | "backoff" | "ok" | "failed";
  wait_ms: number;
  retry_at_ms: number;
  attempt: number;
  status: number | null;
  message: string | null;
};

export type SessionRow = {
  id: string;
  title: string | null;
  status: string | null;
  mode: string | null;
  created_at: string | null;
  nodes: number;
  derived: number;
  turns: number;
  events: number;
};

export type DerivedRow = { key: string; value: unknown; rule: string | null; stale: boolean | null; version: number | null };

export function since(at: string | null | undefined): string {
  if (!at) return "";
  const s = Math.round((Date.now() - new Date(at).getTime()) / 1000);
  if (s < 60) return `${Math.max(s, 0)}s ago`;
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  if (s < 86400) return `${Math.round(s / 3600)} h ago`;
  return new Date(at).toLocaleDateString();
}
