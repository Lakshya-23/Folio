// One list of the website's pages: the sidebar, page headers and the intro page's guide all read it, so a page has
// the same name and the same one-line explanation everywhere.
import {
  RiBarChartBoxLine,
  RiBracesLine,
  RiChat3Line,
  RiCompass3Line,
  RiFunctionLine,
  RiListCheck3,
  RiNodeTree,
  RiRobot2Line,
  RiSettings3Line,
  RiTimerLine,
  type RemixiconComponentType,
} from "@remixicon/react";

export type Section = {
  slug: string;
  label: string;
  icon: RemixiconComponentType;
  /** What the page shows, in plain words, for someone who has never seen Folio. */
  description: string;
};

/** Pages of one session, in the order a newcomer should read them. */
export const SESSION_SECTIONS: Section[] = [
  {
    slug: "graph",
    label: "Graph",
    icon: RiNodeTree,
    description:
      "Everything this session stored in Relate, as nodes and relationships. Click any node to trace where it came from.",
  },
  {
    slug: "derive",
    label: "Derived values",
    icon: RiFunctionLine,
    description:
      "Counts, totals and policy checks that Folio computes from facts with rules. Each one links to its inputs and is recomputed when they change.",
  },
  {
    slug: "memory",
    label: "Memory",
    icon: RiChat3Line,
    description:
      "Events go in, the extractor turns them into facts, and questions are answered from those facts and the derived values.",
  },
  {
    slug: "agent",
    label: "Agent",
    icon: RiRobot2Line,
    description:
      "An agent that plans, reads documents and cites evidence. Its prompt is rebuilt from the graph every turn, under a token budget.",
  },
  {
    slug: "inspect",
    label: "Inspect",
    icon: RiBracesLine,
    description: "Look straight into the Relate store: read-only Cypher, the hybrid search the agent uses, and exports.",
  },
];

export const START_PAGES: (Section & { href: string })[] = [
  {
    slug: "",
    href: "/",
    label: "Introduction",
    icon: RiCompass3Line,
    description: "What Folio is, how it uses Relate, and where to find everything.",
  },
  {
    slug: "bench",
    href: "/bench",
    label: "Benchmark",
    icon: RiBarChartBoxLine,
    description: "Folio against baselines on MemDerive, a public benchmark for memory over changing data.",
  },
];

export const SYSTEM_PAGES: (Section & { href: string })[] = [
  {
    slug: "sessions",
    href: "/sessions",
    label: "All sessions",
    icon: RiListCheck3,
    description: "Each session is a separate memory: its own events, facts, rules and agent runs.",
  },
  {
    slug: "traces",
    href: "/traces",
    label: "Traces",
    icon: RiTimerLine,
    description: "Timing of every model call, recall and recompute, recorded as OpenTelemetry spans.",
  },
  {
    slug: "setup",
    href: "/setup",
    label: "Setup",
    icon: RiSettings3Line,
    description: "Model keys, models per role, limits, and connecting Folio to Claude Code.",
  },
];

export const sectionOf = (slug: string) => SESSION_SECTIONS.find((s) => s.slug === slug);

/**
 * A readable session name. Task titles are stored cut at 80 characters, often mid-word, so cut back to the last
 * whole word.
 */
export function sessionName(s: { id: string; title?: string | null } | undefined, demoId?: string | null): string {
  if (!s) return "";
  if (demoId && s.id === demoId) return "Demo: Larkspur Labs offsite";
  const t = (s.title ?? "").trim();
  if (!t || t === s.id) return s.id;
  if (t.length < 78) return t;
  const cut = t.slice(0, t.lastIndexOf(" ", 76)).replace(/[\s,.;:(-]+$/, "");
  return `${cut}…`;
}
