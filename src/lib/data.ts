// Server-side loading of exported sessions (public/sessions/*.json) for the Replay page.
import { promises as fs } from "node:fs";
import path from "node:path";

import type { SessionExport } from "@/lib/folio";

const SESSIONS_DIR = path.join(process.cwd(), "public", "sessions");

export async function loadSession(id: string): Promise<SessionExport | null> {
  try {
    const raw = await fs.readFile(path.join(SESSIONS_DIR, `${id}.json`), "utf8");
    return JSON.parse(raw) as SessionExport;
  } catch {
    return null;
  }
}
