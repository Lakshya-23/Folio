import { Badge } from "@/components/ui/badge";
import { type DerivedNode, type FactNode, fmtValue, short } from "@/lib/folio";

// The hero is a real derivation, drawn as a ladder: each indent means "computed from".

function Fact({ f }: { f: FactNode }) {
  return (
    <li className="flex flex-col gap-0.5 py-1.5">
      <span className="text-sm">
        {f.subject} {f.predicate.replaceAll("_", " ")} <span className="font-semibold">{f.object ?? fmtValue(f.value_num)}</span>
      </span>
      {f.source ? (
        <span className="text-xs text-muted-foreground">
          {short(f.source.occurred_at)}, from “{f.source.text}”
        </span>
      ) : (
        f.valid_from && <span className="text-xs text-muted-foreground">true since {short(f.valid_from)}</span>
      )}
    </li>
  );
}

function Rung({ node, depth }: { node: DerivedNode; depth: number }) {
  const facts = node.inputs.filter((i): i is FactNode => i.type === "fact");
  const derived = node.inputs.filter((i): i is DerivedNode => i.type === "derived");
  return (
    <li className="flex flex-col gap-1 py-1.5">
      <span className="font-mono text-sm">
        {node.key} = <span className="font-semibold">{fmtValue(node.value)}</span>
      </span>
      {node.rule && (
        <span className="text-xs text-muted-foreground">
          {node.rule.expr ? `rule: ${node.rule.expr}` : `rule: ${node.rule.kind} of ${String(node.rule.match?.predicate ?? "facts")}`}
        </span>
      )}
      {(derived.length > 0 || facts.length > 0) && depth < 3 && (
        <ul className="ml-1 border-l-2 border-primary/30 pl-4">
          {derived.map((d) => (
            <Rung key={d.key} node={d} depth={depth + 1} />
          ))}
          {facts.slice(0, 4).map((f) => (
            <Fact key={f.id} f={f} />
          ))}
          {facts.length > 4 && <li className="py-1 text-xs text-muted-foreground">and {facts.length - 4} more facts</li>}
        </ul>
      )}
    </li>
  );
}

export function ProvenanceHero({ tree, session }: { tree: DerivedNode; session: string }) {
  return (
    <figure className="flex flex-col gap-4 rounded-3xl border bg-card p-6 sm:p-8">
      <div className="flex flex-col gap-1">
        <span className="break-all font-mono text-base text-muted-foreground">{tree.key}</span>
        <span className="font-heading text-5xl font-semibold tracking-tight sm:text-6xl">{fmtValue(tree.value)}</span>
        {tree.rule_source_text && (
          <span className="max-w-prose text-sm text-muted-foreground">Because: “{tree.rule_source_text}”</span>
        )}
      </div>
      <ul className="border-l-2 border-primary pl-4">
        {tree.inputs.map((i) =>
          i.type === "derived" ? <Rung key={i.key} node={i} depth={1} /> : <Fact key={i.id} f={i} />,
        )}
      </ul>
      <figcaption className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
        <Badge variant="secondary">version {tree.version ?? 1}</Badge>
        Recomputed when any fact below it changed. Session {session}.
      </figcaption>
    </figure>
  );
}
