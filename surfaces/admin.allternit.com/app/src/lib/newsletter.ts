// Newsletter issues (CONTRACT.md §10): monthly, opt-in only.
export type IssueStatus = "draft" | "approved" | "sent";

export interface NewsletterIssue {
  id: string;
  ref: string;
  subject: string;
  bodyMd: string;
  status: IssueStatus;
  createdAt: string | null;
  sentAt: string | null;
}

export function toIssue(r: Record<string, any>): NewsletterIssue {
  return {
    id: String(r.id),
    ref: String(r.ref ?? ""),
    subject: String(r.subject ?? ""),
    bodyMd: String(r.body_md ?? r.bodyMd ?? ""),
    status: (r.status ?? "draft") as IssueStatus,
    createdAt: r.created_at ?? r.createdAt ?? null,
    sentAt: r.sent_at ?? r.sentAt ?? null,
  };
}

/** Next month's ref, YYYY-MM. */
export function nextRef(now = new Date()) {
  const d = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth() + 1, 1));
  return `${d.getUTCFullYear()}-${String(d.getUTCMonth() + 1).padStart(2, "0")}`;
}
