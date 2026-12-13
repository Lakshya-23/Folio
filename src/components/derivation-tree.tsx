"use client";

import { RiArrowRightSLine, RiFileTextLine, RiFunctionLine } from "@remixicon/react";

import { Badge } from "@/components/ui/badge";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { type DerivedNode, type FactNode, fmtValue, short } from "@/lib/folio";

function FactRow({ f }: { f: FactNode }) {
  return (
    <div className="flex flex-col gap-1 rounded-lg border bg-muted/40 p-2 text-sm">
      <div className="flex flex-wrap items-center gap-2">
        <RiFileTextLine className="size-4 text-muted-foreground" />
        <span className="font-medium">{f.subject}</span>
        <span className="text-muted-foreground">{f.predicate.replaceAll("_", " ")}</span>
        <span className="font-medium">{f.object ?? fmtValue(f.value_num)}</span>
        {f.active === false && <Badge variant="outline">superseded</Badge>}
        <span className="ml-auto text-xs text-muted-foreground">{short(f.valid_from)}</span>
      </div>
      {f.source && (
        <p className="pl-6 text-xs text-muted-foreground">
          from <span className="font-mono">{f.source.id}</span>: “{f.source.text}”
        </p>
      )}
    </div>
  );
}

export function DerivationTree({ node, depth = 0 }: { node: DerivedNode; depth?: number }) {
  return (
    <Collapsible defaultOpen={depth < 2} className="flex flex-col gap-2">
      <CollapsibleTrigger className="group flex w-full items-center gap-2 rounded-lg px-1 py-1 text-left hover:bg-muted">
        <RiArrowRightSLine className="size-4 transition-transform group-data-[panel-open]:rotate-90" />
        <RiFunctionLine className="size-4 text-primary" />
        <span className="font-mono text-sm">{node.key}</span>
        <span className="text-sm">=</span>
        <Badge>{fmtValue(node.value)}</Badge>
        {node.stale && <Badge variant="destructive">stale</Badge>}
        {node.rule && (
          <span className="ml-auto truncate text-xs text-muted-foreground">
            {node.rule.kind}
            {node.rule.expr ? `: ${node.rule.expr}` : ""}, version {node.version ?? 1}
          </span>
        )}
      </CollapsibleTrigger>
      <CollapsibleContent className="flex flex-col gap-2 border-l pl-4 ml-3">
        {node.rule_source_text && (
          <p className="text-xs text-muted-foreground">Rule from: “{node.rule_source_text}”</p>
        )}
        {node.inputs.map((i) =>
          i.type === "derived" ? (
            <DerivationTree key={i.key} node={i} depth={depth + 1} />
          ) : (
            <FactRow key={i.id} f={i} />
          ),
        )}
        {node.inputs.length === 0 && <p className="text-xs text-muted-foreground">No inputs (empty group).</p>}
      </CollapsibleContent>
    </Collapsible>
  );
}
