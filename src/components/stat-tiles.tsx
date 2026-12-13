import Link from "next/link";

import type { RemixiconComponentType } from "@remixicon/react";

export type Stat = { icon: RemixiconComponentType; label: string; value: React.ReactNode; color?: string; href?: string };

/** A row of numbers with an icon each; the label says what is counted. */
export function StatTiles({ stats }: { stats: Stat[] }) {
  return (
    <dl className="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-[repeat(auto-fit,minmax(9rem,1fr))]">
      {stats.map((s) => {
        const body = (
          <>
            <span
              className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-muted"
              style={s.color ? { color: s.color } : undefined}
            >
              <s.icon className="size-4.5" />
            </span>
            <div className="flex min-w-0 flex-col">
              <dd className="text-xl font-semibold leading-tight tabular-nums">{s.value}</dd>
              <dt className="truncate text-xs text-muted-foreground">{s.label}</dt>
            </div>
          </>
        );
        const cls = "flex items-center gap-3 rounded-xl border bg-card p-3";
        return s.href ? (
          <Link key={s.label} href={s.href} className={`${cls} transition-colors hover:bg-muted/50`}>
            {body}
          </Link>
        ) : (
          <div key={s.label} className={cls}>
            {body}
          </div>
        );
      })}
    </dl>
  );
}
