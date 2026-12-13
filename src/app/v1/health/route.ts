// Health check for the "Starting backend…" screen. Answers 503 quietly while `folio serve` is still
// compiling or starting (the generic /v1 rewrite would log a connection error on every poll).
const API = process.env.FOLIO_API ?? "http://127.0.0.1:8787";

export const dynamic = "force-dynamic";

export async function GET() {
  try {
    const r = await fetch(`${API}/v1/health`, { cache: "no-store" });
    return new Response(await r.text(), { status: r.status, headers: { "content-type": "application/json" } });
  } catch {
    return Response.json({ ok: false, starting: true }, { status: 503 });
  }
}
