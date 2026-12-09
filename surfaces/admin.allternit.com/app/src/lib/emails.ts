// GET /api/v1/admin/emails (CONTRACT.md §6-§7).
export interface AdminEmail {
  id: string;
  userId: string;
  email: string | null;
  kind: string;
  ref: string | null;
  status: string;
  createdAt: string | null;
  subject: string | null;
}

export interface EmailsResponse {
  emails: AdminEmail[];
}

export interface EmailPreview {
  subject: string;
  html: string;
  text: string;
}

export const STATUS_TONE: Record<string, string> = {
  queued: "text-[var(--status-warning)]",
  sent: "text-[var(--status-success)]",
  skipped: "text-[var(--text-tertiary)]",
  failed: "text-[var(--status-error)]",
};

export const statusLabel = (status: string) => (status === "queued" ? "Waiting for your OK" : status);
