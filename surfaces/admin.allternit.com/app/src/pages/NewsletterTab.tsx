import React, { useCallback, useEffect, useState } from "react";
import { ApiError, errorText, useApi } from "@/lib/api";
import { formatTime } from "@/lib/format";
import { markdownToHtml } from "@/lib/markdown";
import { listOf } from "@/lib/surveys";
import { nextRef, toIssue, type NewsletterIssue } from "@/lib/newsletter";
import { CARD, ErrorLine, INPUT, PRIMARY_BUTTON, QUIET_BUTTON, Skeleton, TABLE_HEAD } from "@/components/ui";

// Monthly newsletter, opt-in only (CONTRACT.md §10): GET/POST/PUT /api/v1/admin/newsletter/issues,
// POST /api/v1/admin/newsletter/issues/:id/send (broadcast to newsletter subscribers).

const STATUS_TONE: Record<string, string> = {
  draft: "text-[var(--text-secondary)]",
  approved: "text-[var(--status-warning)]",
  sent: "text-[var(--status-success)]",
};

type Draft = { id: string | null; ref: string; subject: string; bodyMd: string };

export function NewsletterTab() {
  const api = useApi();
  const [issues, setIssues] = useState<NewsletterIssue[] | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    setError(null);
    try {
      setIssues(listOf(await api<any>("/api/v1/admin/newsletter/issues"), "issues").map(toIssue));
    } catch (e) {
      setIssues([]);
      setError(errorText(e, "Unable to load newsletter issues"));
    }
  }, [api]);

  useEffect(() => {
    void load();
  }, [load]);

  const run = async (label: string, fn: () => Promise<unknown>, done: string) => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await fn();
      setNotice(done);
      await load();
      return true;
    } catch (e) {
      setError(e instanceof ApiError && e.status === 409 ? `Not sent: ${e.message}` : errorText(e, label));
      return false;
    } finally {
      setBusy(false);
    }
  };

  const save = async () => {
    if (!draft) return;
    const body = { ref: draft.ref.trim(), subject: draft.subject.trim(), body_md: draft.bodyMd };
    const ok = await run(
      "Unable to save the issue",
      () =>
        draft.id
          ? api(`/api/v1/admin/newsletter/issues/${encodeURIComponent(draft.id)}`, { method: "PUT", body })
          : api("/api/v1/admin/newsletter/issues", { method: "POST", body }),
      "Draft saved.",
    );
    if (ok) setDraft(null);
  };

  const approve = (issue: NewsletterIssue) =>
    run(
      "Unable to approve",
      () => api(`/api/v1/admin/newsletter/issues/${encodeURIComponent(issue.id)}`, { method: "PUT", body: { status: "approved" } }),
      `Approved ${issue.ref}. Send it when you are ready.`,
    );

  const send = (issue: NewsletterIssue) => {
    if (!window.confirm(`Send "${issue.subject}" to every newsletter subscriber now?`)) return;
    void run(
      "Unable to send",
      () => api(`/api/v1/admin/newsletter/issues/${encodeURIComponent(issue.id)}/send`, { method: "POST", body: {} }),
      `Sending ${issue.ref} to subscribers, 1 email per second.`,
    );
  };

  return (
    <div className="space-y-4">
      <div className="flex items-center justify-between gap-2">
        <p className="text-[13px] text-[var(--text-secondary)]">A short monthly product update. Only people who opted in get it.</p>
        <button
          type="button"
          className={PRIMARY_BUTTON}
          disabled={draft !== null}
          onClick={() => setDraft({ id: null, ref: nextRef(), subject: "", bodyMd: "" })}
        >
          New issue
        </button>
      </div>
      <ErrorLine message={error} />
      {notice && <p className="text-[13px] text-[var(--status-success)]">{notice}</p>}

      {draft && (
        <div className="grid gap-4 xl:grid-cols-2">
          <section className={`${CARD} space-y-3 p-4`}>
            <div className="grid grid-cols-[120px_1fr] gap-3">
              <label className="block">
                <span className="text-[12px] text-[var(--text-secondary)]">Month</span>
                <input
                  className={`${INPUT} mt-1 w-full py-1.5`}
                  value={draft.ref}
                  disabled={draft.id !== null}
                  placeholder="2026-12"
                  onChange={(e) => setDraft({ ...draft, ref: e.target.value })}
                />
              </label>
              <label className="block">
                <span className="text-[12px] text-[var(--text-secondary)]">Subject</span>
                <input className={`${INPUT} mt-1 w-full py-1.5`} value={draft.subject} onChange={(e) => setDraft({ ...draft, subject: e.target.value })} />
              </label>
            </div>
            <label className="block">
              <span className="text-[12px] text-[var(--text-secondary)]">Body (Markdown)</span>
              <textarea
                className={`${INPUT} mt-1 min-h-[320px] w-full py-1.5 font-mono text-[12px]`}
                value={draft.bodyMd}
                onChange={(e) => setDraft({ ...draft, bodyMd: e.target.value })}
              />
            </label>
            <div className="flex justify-end gap-2">
              <button type="button" className={QUIET_BUTTON} onClick={() => setDraft(null)} disabled={busy}>
                Cancel
              </button>
              <button
                type="button"
                className={PRIMARY_BUTTON}
                onClick={() => void save()}
                disabled={busy || !draft.subject.trim() || !/^\d{4}-\d{2}$/.test(draft.ref.trim())}
              >
                {busy ? "Saving…" : "Save draft"}
              </button>
            </div>
          </section>
          <section className={`${CARD} flex flex-col p-3`} aria-label="Newsletter preview">
            <div className="pb-2 text-[11px] uppercase tracking-[0.08em] text-[var(--text-tertiary)]">
              Preview (text only; the sent email uses the Allternit email layout)
            </div>
            <iframe
              title="Newsletter preview"
              sandbox=""
              srcDoc={markdownToHtml(`# ${draft.subject}\n\n${draft.bodyMd}`)}
              className="min-h-[360px] w-full flex-1 rounded-md border border-[var(--border-subtle)] bg-white"
            />
          </section>
        </div>
      )}

      {issues === null ? (
        <Skeleton lines={3} />
      ) : (
        <div className={`${CARD} overflow-x-auto`}>
          <table className="w-full min-w-[680px] text-left text-[13px]">
            <thead className={TABLE_HEAD}>
              <tr>
                {["Month", "Subject", "Status", "Created", "Sent", ""].map((h, i) => (
                  <th key={i} className="px-3 py-2 font-medium">
                    {h}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {issues.map((issue) => (
                <tr key={issue.id} className="border-t border-[var(--border-subtle)]">
                  <td className="px-3 py-2 tabular-nums">{issue.ref}</td>
                  <td className="px-3 py-2">{issue.subject || "(no subject)"}</td>
                  <td className={`px-3 py-2 ${STATUS_TONE[issue.status] ?? ""}`}>{issue.status}</td>
                  <td className="px-3 py-2 tabular-nums">{formatTime(issue.createdAt)}</td>
                  <td className="px-3 py-2 tabular-nums">{formatTime(issue.sentAt)}</td>
                  <td className="px-3 py-2">
                    <div className="flex justify-end gap-2">
                      {issue.status !== "sent" && (
                        <button
                          type="button"
                          className={QUIET_BUTTON}
                          disabled={busy || draft !== null}
                          onClick={() => setDraft({ id: issue.id, ref: issue.ref, subject: issue.subject, bodyMd: issue.bodyMd })}
                        >
                          {issue.status === "draft" ? "Edit / preview" : "Preview"}
                        </button>
                      )}
                      {issue.status === "draft" && (
                        <button type="button" className={QUIET_BUTTON} disabled={busy} onClick={() => void approve(issue)}>
                          Approve
                        </button>
                      )}
                      {issue.status === "approved" && (
                        <button type="button" className={PRIMARY_BUTTON} disabled={busy} onClick={() => send(issue)}>
                          Send
                        </button>
                      )}
                    </div>
                  </td>
                </tr>
              ))}
              {issues.length === 0 && (
                <tr>
                  <td colSpan={6} className="px-3 py-6 text-center text-[var(--text-secondary)]">
                    No issues yet.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
