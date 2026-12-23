import type { LucideIcon } from "lucide-react";

export function Section({
  id,
  className = "",
  children,
}: {
  id?: string;
  className?: string;
  children: React.ReactNode;
}) {
  return (
    <section id={id} className={`mx-auto w-full max-w-[1168px] px-4 py-14 sm:px-6 sm:py-20 ${className}`}>
      {children}
    </section>
  );
}

/** What a section is about: a small label, a heading and one sentence. */
export function SectionHeader({
  label,
  Glyph,
  title,
  children,
  centered,
}: {
  label: string;
  Glyph: LucideIcon;
  title: string;
  children?: React.ReactNode;
  centered?: boolean;
}) {
  const tag = (
    <p className="chip inline-flex h-8 items-center gap-2 rounded-[10px] pr-3 pl-2.5 text-sm font-medium">
      <Glyph size={15} strokeWidth={2} aria-hidden className="text-primary" />
      {label}
    </p>
  );
  const heading = (
    <h2 className="mt-4 text-[1.75rem]/[1.875rem] tracking-[-0.035rem] text-balance sm:text-[2.5rem]/[2.625rem] sm:tracking-[-0.05rem]">
      {title}
    </h2>
  );
  const text = children && <p className="max-w-[440px] text-base leading-6 text-pretty text-muted">{children}</p>;
  if (centered) {
    return (
      <div className="mx-auto flex max-w-[620px] flex-col items-center gap-0 text-center">
        {tag}
        {heading}
        <div className="mt-3">{text}</div>
      </div>
    );
  }
  return (
    <div className="grid gap-x-16 gap-y-3 lg:grid-cols-[1.2fr_1fr] lg:items-end">
      <div className="max-w-[460px]">
        {tag}
        {heading}
      </div>
      <div className="lg:justify-self-end">{text}</div>
    </div>
  );
}

export function Card({ className = "", children }: { className?: string; children: React.ReactNode }) {
  return <div className={`relative overflow-hidden rounded-[28px] bg-surface ${className}`}>{children}</div>;
}

export function CardText({ title, children, className = "" }: { title: string; children: React.ReactNode; className?: string }) {
  return (
    <div className={className}>
      <h3 className="text-xl leading-[1.4375rem] tracking-[-0.01em]">{title}</h3>
      <p className="mt-2 max-w-[400px] text-base leading-6 text-pretty text-muted">{children}</p>
    </div>
  );
}
