import React from "react";
import { ArrowsClockwise } from "@phosphor-icons/react";

export const QUIET_BUTTON =
  "inline-flex items-center gap-1.5 rounded-md border border-[var(--border-subtle)] px-2.5 py-1.5 text-[12px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:cursor-not-allowed disabled:opacity-50";
export const PRIMARY_BUTTON =
  "inline-flex items-center gap-1.5 rounded-md bg-[var(--accent-primary)] px-3 py-1.5 text-[12px] font-semibold text-[var(--ui-text-inverse)] hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-50";
export const CARD = "rounded-xl border border-[var(--border-subtle)]";
export const TABLE_HEAD = "bg-[var(--bg-secondary)] text-[11px] uppercase tracking-[0.08em] text-[var(--text-tertiary)]";
export const INPUT =
  "rounded-md border border-[var(--border-subtle)] bg-[var(--bg-primary)] px-2 py-1 text-[13px] text-[var(--text-primary)] outline-none focus:border-[var(--text-secondary)]";

export function PageHeader({
  title,
  subtitle,
  onRefresh,
  loading,
  children,
}: {
  title: string;
  subtitle?: React.ReactNode;
  onRefresh?: () => void;
  loading?: boolean;
  children?: React.ReactNode;
}) {
  return (
    <div className="flex flex-wrap items-end justify-between gap-3">
      <div>
        <h1 className="text-[28px] font-bold leading-none tracking-tight text-[var(--text-primary)]">{title}</h1>
        {subtitle && <p className="mt-2 text-[13px] text-[var(--text-secondary)]">{subtitle}</p>}
      </div>
      <div className="flex gap-2">
        {children}
        {onRefresh && (
          <button type="button" className={QUIET_BUTTON} onClick={onRefresh} disabled={loading}>
            <ArrowsClockwise size={14} aria-hidden /> Refresh
          </button>
        )}
      </div>
    </div>
  );
}

export function Chip({ active, onClick, children }: { active: boolean; onClick: () => void; children: React.ReactNode }) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-pressed={active}
      className={`rounded-md border px-3 py-1.5 text-[12px] font-medium ${
        active
          ? "border-[var(--text-primary)] text-[var(--text-primary)]"
          : "border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
      }`}
    >
      {children}
    </button>
  );
}

export function ErrorLine({ message }: { message: string | null }) {
  if (!message) return null;
  return (
    <p role="alert" className="text-[13px] text-[var(--status-error)]">
      {message}
    </p>
  );
}

export function Skeleton({ lines = 5 }: { lines?: number }) {
  return (
    <div className={`${CARD} space-y-2 p-3`} role="status" aria-label="Loading">
      {Array.from({ length: lines }, (_, i) => (
        <div key={i} className="h-5 animate-pulse rounded bg-[var(--bg-tertiary)] motion-reduce:animate-none" />
      ))}
    </div>
  );
}

export function Stat({ label, value }: { label: string; value: React.ReactNode }) {
  return (
    <div className={`${CARD} px-3 py-2`}>
      <div className="text-[11px] uppercase tracking-[0.08em] text-[var(--text-tertiary)]">{label}</div>
      <div className="mt-1 text-[18px] font-semibold tabular-nums text-[var(--text-primary)]">{value}</div>
    </div>
  );
}
