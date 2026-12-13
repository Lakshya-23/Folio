import { RiArrowRightLine } from "@remixicon/react";

import { type DerivedNode, type FactNode, fmtValue, labelColor, short } from "@/lib/folio";

// One real derivation laid out the way the Graph page reads: what happened, what is true, what follows.

type Item = { id: string; title: string; note?: string; dim?: boolean };
type Column = { label: string; color: string; items: Item[] };

function columns(tree: DerivedNode): Column[] {
  // Derived values by depth: the answer on the right, what it was computed from to its left.
  const levels: DerivedNode[][] = [];
  const facts = new Map<string, FactNode>();
  const walk = (n: DerivedNode, d: number) => {
    const level = (levels[d] ??= []);
    if (!level.some((x) => x.key === n.key)) level.push(n);
    for (const i of n.inputs) {
      if (i.type === "derived") walk(i, d + 1);
      else facts.set(i.id, i);
    }
  };
  walk(tree, 0);
  const fs = [...facts.values()].sort((a, b) => (a.valid_from ?? "").localeCompare(b.valid_from ?? ""));
  const events = new Map<string, Item>();
  for (const f of fs) {
    if (f.source && !events.has(f.source.id)) {
      events.set(f.source.id, { id: f.source.id, title: f.source.text, note: short(f.source.occurred_at) });
    }
  }
  const derivedCols: Column[] = levels
    .slice()
    .reverse()
    .map((lvl, i, all) => ({
      label: i === all.length - 1 ? "Answer" : "Derived",
      color: labelColor("Derived"),
      items: lvl.map((n) => ({
        id: n.key,
        title: `${n.key} = ${fmtValue(n.value)}`,
        note: n.rule?.expr ? `rule: ${n.rule.expr}` : n.rule ? `${n.rule.kind} of ${String(n.rule.match?.predicate ?? "facts")}` : undefined,
      })),
    }));
  return [
    { label: "Events", color: labelColor("Event"), items: [...events.values()].slice(0, 4) },
    {
      label: "Facts",
      color: labelColor("Fact"),
      items: fs.slice(0, 4).map((f) => ({
        id: f.id,
        title: `${f.subject} ${f.predicate.replaceAll("_", " ")} ${f.object ?? fmtValue(f.value_num)}`,
        dim: f.active === false,
      })),
    },
    ...derivedCols,
  ].filter((c) => c.items.length > 0);
}

export function ProvenanceStrip({ tree }: { tree: DerivedNode }) {
  const cols = columns(tree);
  return (
    <div className="grid gap-3 md:grid-flow-col md:auto-cols-fr md:items-center">
      {cols.map((c, i) => (
        <div key={c.label + i} className="flex items-center gap-3">
          <div className="flex min-w-0 flex-1 flex-col gap-2">
            <span className="text-xs font-medium text-muted-foreground">{c.label}</span>
            {c.items.map((it) => (
              <div
                key={it.id}
                className={`rounded-lg border-l-4 bg-card px-3 py-2 text-sm shadow-xs ring-1 ring-border ${it.dim ? "opacity-50" : ""} ${c.label === "Answer" ? "font-semibold" : ""}`}
                style={{ borderLeftColor: c.color }}
              >
                <span className="line-clamp-2 break-words">{it.title}</span>
                {it.note && <span className="mt-0.5 block text-xs font-normal text-muted-foreground">{it.note}</span>}
              </div>
            ))}
          </div>
          {i < cols.length - 1 && <RiArrowRightLine aria-hidden className="hidden size-4 shrink-0 text-muted-foreground md:block" />}
        </div>
      ))}
    </div>
  );
}
