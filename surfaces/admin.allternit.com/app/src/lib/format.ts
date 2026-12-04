export function formatDate(value: string | null | undefined) {
  if (!value) return "—";
  const date = new Date(value);
  return Number.isNaN(date.getTime())
    ? "—"
    : date.toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });
}

export function formatTime(value: string | null | undefined) {
  if (!value) return "—";
  const date = new Date(value);
  return Number.isNaN(date.getTime())
    ? "—"
    : date.toLocaleString(undefined, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
}

/** "2 h ago", "1 d ago", "never". */
export function relativeTime(value: string | null | undefined, now = Date.now()) {
  if (!value) return "never";
  const t = new Date(value).getTime();
  if (Number.isNaN(t)) return "never";
  const minutes = Math.max(0, Math.round((now - t) / 60000));
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours} h ago`;
  const days = Math.round(hours / 24);
  if (days < 60) return `${days} d ago`;
  return formatDate(value);
}

export const money = (value: number | null | undefined) =>
  value == null ? "—" : value.toLocaleString(undefined, { style: "currency", currency: "USD" });

/** Segment ids from CONTRACT.md §8, as people read them. Unknown ids show as written. */
export const SEGMENT_LABELS: Record<string, string> = {
  no_first_chat_48h: "No first chat",
  heavy_coder: "Heavy coder",
  sales_bot_no_inbox: "Sales bot, no inbox",
  idle_computer_7d: "Idle computer",
  weekly_recap: "Weekly recap",
  power_free: "Power user (free)",
};

export const SEGMENT_TONE: Record<string, string> = {
  no_first_chat_48h: "text-[var(--status-error)]",
  heavy_coder: "text-[var(--accent-highlight)]",
  sales_bot_no_inbox: "text-[var(--status-warning)]",
  idle_computer_7d: "text-[var(--status-warning)]",
  weekly_recap: "text-[var(--text-secondary)]",
  power_free: "text-[var(--status-success)]",
};

export const segmentLabel = (id: string) => SEGMENT_LABELS[id] ?? id.replace(/_/g, " ");

/** customer_emails.kind values (existing + CONTRACT.md §6). */
export const EMAIL_KIND_LABELS: Record<string, string> = {
  welcome: "Welcome",
  plan_started: "Plan",
  computer_ready: "Computer",
  gift_first_bot: "Gift: first bot",
  gift_code_reviewer: "Gift: code reviewer",
  gift_connect_inbox: "Gift: connect inbox",
  gift_idle_computer: "Gift: idle computer",
  weekly_recap: "Weekly recap",
  thanks_survey: "Thanks + survey",
  newsletter: "Newsletter",
};

export const emailKindLabel = (kind: string) => EMAIL_KIND_LABELS[kind] ?? kind;
