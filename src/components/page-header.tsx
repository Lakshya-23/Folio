import type { RemixiconComponentType } from "@remixicon/react";

export function PageHeader({
  title,
  description,
  children,
  level = 1,
  icon: Icon,
}: {
  title: React.ReactNode;
  icon?: RemixiconComponentType;
  description?: React.ReactNode;
  children?: React.ReactNode;
  /** 2 inside a tab of a page that already has its own title. */
  level?: 1 | 2;
}) {
  const H = level === 1 ? "h1" : "h2";
  return (
    <div className="flex flex-wrap items-center gap-4">
      {Icon && (
        <span className="flex size-10 shrink-0 items-center justify-center rounded-xl bg-primary/10 text-primary">
          <Icon className="size-5" />
        </span>
      )}
      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
        <H className={`font-heading font-semibold tracking-tight ${level === 1 ? "text-2xl" : "text-lg"}`}>{title}</H>
        {description && <p className="max-w-prose text-sm leading-relaxed text-muted-foreground">{description}</p>}
      </div>
      {children && <div className="flex flex-wrap items-center gap-2">{children}</div>}
    </div>
  );
}
