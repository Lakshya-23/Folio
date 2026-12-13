import type { NextConfig } from "next";

// Local app: `npm run dev` starts `folio serve` (Rust API on 127.0.0.1:8787) and this Next.js server.
// The browser only talks to Next; /v1/* is proxied to the API, so there is no CORS and no server URL to set.
const API = process.env.FOLIO_API ?? "http://127.0.0.1:8787";

const nextConfig: NextConfig = {
  // The floating dev badge covered the sidebar footer.
  devIndicators: false,
  async rewrites() {
    return [{ source: "/v1/:path*", destination: `${API}/v1/:path*` }];
  },
  // Pages that were merged in the 2026-12 reorganisation keep working as links.
  async redirects() {
    return [
      { source: "/status", destination: "/setup?tab=status", permanent: false },
      { source: "/settings", destination: "/setup?tab=settings", permanent: false },
      { source: "/connect", destination: "/setup?tab=claude-code", permanent: false },
      { source: "/s/:id/overview", destination: "/s/:id/graph", permanent: false },
      { source: "/s/:id/context", destination: "/s/:id/agent?tab=context", permanent: false },
      { source: "/s/:id/query", destination: "/s/:id/inspect?tab=query", permanent: false },
      { source: "/s/:id/export", destination: "/s/:id/inspect?tab=export", permanent: false },
    ];
  },
  turbopack: {
    rules: {
      "*.css": {
        loaders: ["@tailwindcss/turbopack"],
        as: "*.css",
      },
    },
  },
};

export default nextConfig;
