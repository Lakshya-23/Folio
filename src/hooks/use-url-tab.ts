"use client";

import { useState, useSyncExternalStore } from "react";

function subscribe(fn: () => void) {
  window.addEventListener("popstate", fn);
  return () => window.removeEventListener("popstate", fn);
}

/**
 * The active tab, kept in `?tab=` so links can open a page on a given tab (read on the client: some pages are
 * static). Picking a tab updates the URL without a navigation.
 */
export function useUrlTab<T extends string>(tabs: readonly T[], fallback: T): [T, (t: string) => void] {
  const fromUrl = useSyncExternalStore(
    subscribe,
    () => new URLSearchParams(window.location.search).get("tab"),
    () => null,
  );
  const [picked, setPicked] = useState<string | null>(null);
  const want = picked ?? fromUrl;
  const tab = (tabs as readonly string[]).includes(want ?? "") ? (want as T) : fallback;
  function set(t: string) {
    setPicked(t);
    const url = new URL(window.location.href);
    url.searchParams.set("tab", t);
    window.history.replaceState(window.history.state, "", url);
  }
  return [tab, set];
}
