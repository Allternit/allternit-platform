import React, { useCallback, useEffect, useMemo, useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import { X } from "@phosphor-icons/react";
import { ApiError, errorText, useApi } from "@/lib/api";
import { EMAIL_KIND_LABELS, emailKindLabel, formatTime } from "@/lib/format";
import { STATUS_TONE, statusLabel, type AdminEmail, type EmailPreview, type EmailsResponse } from "@/lib/emails";
import { CARD, Chip, ErrorLine, INPUT, PRIMARY_BUTTON, PageHeader, QUIET_BUTTON, Skeleton, TABLE_HEAD } from "@/components/ui";
import { BroadcastDialog } from "@/components/BroadcastDialog";
import { NewsletterTab } from "@/pages/NewsletterTab";

// Segment-triggered gift emails (CONTRACT.md §6). The nightly job queues rows; nothing sends
// until an admin approves here, and cloud-api refuses (409 + reason) while the env gates are off.

const STATUSES = ["queued", "sent", "skipped", "failed", "all"] as const;

/** A 409 means a send gate is off; say that plainly with the server's reason. */
function approveError(err: unknown) {
  if (err instanceof ApiError && err.status === 409) return `Not sent: ${err.message}`;
  return errorText(err, "Unable to approve");
}

function PreviewPanel({ id, onClose }: { id: string; onClose: () => void }) {
  const api = useApi();
  const [preview, setPreview] = useState<EmailPreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [view, setView] = useState<"html" | "text">("html");

  useEffect(() => {
    let live = true;
    setPreview(null);
    setError(null);
    api<EmailPreview>(`/api/v1/admin/emails/${encodeURIComponent(id)}/preview`)
      .then((p) => live && setPreview(p))
      .catch((e) => live && setError(errorText(e, "Unable to load the preview")));
    return () => {
      live = false;
    };
  }, [api, id]);

  return (
    <aside className={`${CARD} flex min-h-[560px] flex-col bg-[var(--bg-secondary)]`} aria-label="Email preview">
      <div className="flex items-start justify-between gap-2 border-b border-[var(--border-subtle)] p-3">
        <div className="min-w-0">
          <div className="text-[11px] uppercase tracking-[0.08em] text-[var(--text-tertiary)]">Preview</div>
          <div className="truncate font-medium">{preview?.subject ?? "…"}</div>
        </div>
        <div className="flex shrink-0 gap-2">
          <Chip active={view === "html"} onClick={() => setView("html")}>HTML</Chip>
          <Chip active={view === "text"} onClick={() => setView("text")}>Text</Chip>
          <button type="button" className={QUIET_BUTTON} onClick={onClose} aria-label="Close preview">
            <X size={14} aria-hidden />
          </button>
        </div>
      </div>
      <div className="flex-1 p-3">
        <ErrorLine message={error} />
        {!preview && !error && <Skeleton lines={4} />}
        {preview &&
          (view === "html" ? (
            // Empty sandbox: no scripts, no same-origin access, no forms, no top navigation.
            <iframe
              title={`Preview: ${preview.subject}`}
              sandbox=""
              srcDoc={preview.html}
              className="h-full min-h-[480px] w-full rounded-md border border-[var(--border-subtle)] bg-white"
            />
          ) : (
            <pre className="whitespace-pre-wrap font-mono text-[12px] text-[var(--text-secondary)]">{preview.text}</pre>
          ))}
      </div>
    </aside>
  );
}

export function EmailsPage() {
  const [params, setParams] = useSearchParams();
  const tab = params.get("tab") === "newsletter" ? "newsletter" : "queue";
  const setTab = (value: "queue" | "newsletter") => {
    const next = new URLSearchParams();
    if (value === "newsletter") next.set("tab", "newsletter");
    setParams(next, { replace: true });
  };
  return (
    <div className="space-y-5">
      <div className="flex gap-2" role="tablist" aria-label="Emails">
        <Chip active={tab === "queue"} onClick={() => setTab("queue")}>Customer emails</Chip>
        <Chip active={tab === "newsletter"} onClick={() => setTab("newsletter")}>Newsletter</Chip>
      </div>
      {tab === "queue" ? <EmailQueue /> : (
        <>
          <PageHeader title="Newsletter" />
          <NewsletterTab />
        </>
      )}
    </div>
  );
}

function EmailQueue() {
  const api = useApi();
  const [params, setParams] = useSearchParams();
  const [broadcastOpen, setBroadcastOpen] = useState(false);
  const status = params.get("status") ?? "queued";
  const kind = params.get("kind") ?? "";
  const previewId = params.get("preview");
  const [emails, setEmails] = useState<AdminEmail[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());

  const setParam = (key: string, value: string | null) => {
    const next = new URLSearchParams(params);
    if (value) next.set(key, value);
    else next.delete(key);
    setParams(next, { replace: true });
  };

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const q = new URLSearchParams({ limit: "500" });
      if (status !== "all") q.set("status", status);
      if (kind) q.set("kind", kind);
      const d = await api<EmailsResponse>(`/api/v1/admin/emails?${q}`);
      setEmails(d.emails ?? []);
      setSelected(new Set());
    } catch (e) {
      setError(errorText(e, "Unable to load emails"));
    } finally {
      setLoading(false);
    }
  }, [api, status, kind]);

  useEffect(() => {
    void load();
  }, [load]);

  const queued = useMemo(() => (emails ?? []).filter((m) => m.status === "queued"), [emails]);
  const allSelected = queued.length > 0 && queued.every((m) => selected.has(m.id));

  const approveOne = async (m: AdminEmail) => {
    setBusy(m.id);
    setError(null);
    setNotice(null);
    try {
      await api(`/api/v1/admin/emails/${encodeURIComponent(m.id)}/approve`, { method: "POST", body: {} });
      setNotice(`Approved: ${m.subject ?? emailKindLabel(m.kind)} to ${m.email ?? m.userId}.`);
      await load();
    } catch (e) {
      setError(approveError(e));
    } finally {
      setBusy(null);
    }
  };

  // approve-batch takes one kind per call ({ kind, ids }), so send one call per kind.
  const approveBatch = async () => {
    const picked = queued.filter((m) => selected.has(m.id));
    if (!picked.length) return;
    const byKind = new Map<string, string[]>();
    for (const m of picked) byKind.set(m.kind, [...(byKind.get(m.kind) ?? []), m.id]);
    if (!window.confirm(`Send ${picked.length} email${picked.length === 1 ? "" : "s"} now?`)) return;
    setBusy("batch");
    setError(null);
    setNotice(null);
    const failures: string[] = [];
    for (const [k, ids] of byKind) {
      try {
        await api("/api/v1/admin/emails/approve-batch", { method: "POST", body: { kind: k, ids } });
      } catch (e) {
        failures.push(`${emailKindLabel(k)}: ${approveError(e)}`);
      }
    }
    if (failures.length) setError(failures.join(" · "));
    else setNotice(`Approved ${picked.length} email${picked.length === 1 ? "" : "s"}.`);
    setBusy(null);
    await load();
  };

  const toggle = (id: string) =>
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  return (
    <div className="space-y-5">
      <PageHeader
        title="Emails"
        subtitle="Gift and recap emails the nightly segment job queued. Nothing sends until you approve it."
        onRefresh={() => void load()}
        loading={loading}
      >
        <button type="button" className={QUIET_BUTTON} onClick={() => setBroadcastOpen(true)}>
          New broadcast
        </button>
        <button
          type="button"
          className={PRIMARY_BUTTON}
          disabled={busy !== null || selected.size === 0}
          onClick={() => void approveBatch()}
        >
          {busy === "batch" ? "Approving…" : `Approve batch${selected.size ? ` (${selected.size})` : ""}`}
        </button>
      </PageHeader>

      <div className="flex flex-wrap items-center gap-2">
        {STATUSES.map((s) => (
          <Chip key={s} active={status === s} onClick={() => setParam("status", s === "queued" ? null : s)}>
            {s === "queued" ? "Waiting for OK" : s.charAt(0).toUpperCase() + s.slice(1)}
          </Chip>
        ))}
        <label className="ml-auto flex items-center gap-2 text-[12px] text-[var(--text-secondary)]">
          Kind
          <select className={INPUT} value={kind} onChange={(e) => setParam("kind", e.target.value || null)}>
            <option value="">All kinds</option>
            {Object.entries(EMAIL_KIND_LABELS).map(([value, label]) => (
              <option key={value} value={value}>
                {label}
              </option>
            ))}
          </select>
        </label>
      </div>

      <ErrorLine message={error} />
      {notice && <p className="text-[13px] text-[var(--status-success)]">{notice}</p>}

      <div className={`grid gap-4 ${previewId ? "xl:grid-cols-[minmax(0,1fr)_480px]" : ""}`}>
        {loading && !emails ? (
          <Skeleton lines={5} />
        ) : (
          emails && (
            <div className={`${CARD} self-start overflow-x-auto`}>
              <table className="w-full min-w-[760px] text-left text-[13px]">
                <thead className={TABLE_HEAD}>
                  <tr>
                    <th className="w-8 px-3 py-2">
                      <input
                        type="checkbox"
                        aria-label="Select all waiting emails"
                        checked={allSelected}
                        disabled={queued.length === 0}
                        onChange={() => setSelected(allSelected ? new Set() : new Set(queued.map((m) => m.id)))}
                      />
                    </th>
                    {["Email", "Who gets it", "Kind", "Status", "Created", ""].map((h, i) => (
                      <th key={i} className="px-3 py-2 font-medium">
                        {h}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {emails.map((m) => (
                    <tr
                      key={m.id}
                      className={`border-t border-[var(--border-subtle)] ${previewId === m.id ? "bg-[var(--surface-hover)]" : ""}`}
                    >
                      <td className="px-3 py-2">
                        {m.status === "queued" && (
                          <input
                            type="checkbox"
                            aria-label={`Select ${m.subject ?? m.id}`}
                            checked={selected.has(m.id)}
                            onChange={() => toggle(m.id)}
                          />
                        )}
                      </td>
                      <td className="px-3 py-2">
                        <button type="button" className="text-left hover:underline" onClick={() => setParam("preview", m.id)}>
                          {m.subject ?? "(no subject)"}
                        </button>
                        {m.ref && <div className="text-[12px] text-[var(--text-tertiary)]">{m.ref}</div>}
                      </td>
                      <td className="px-3 py-2">
                        <Link to={`/customers/${encodeURIComponent(m.userId)}`} className="hover:underline">
                          {m.email ?? m.userId}
                        </Link>
                      </td>
                      <td className="px-3 py-2 text-[var(--text-secondary)]">{emailKindLabel(m.kind)}</td>
                      <td className={`px-3 py-2 ${STATUS_TONE[m.status] ?? ""}`}>{statusLabel(m.status)}</td>
                      <td className="px-3 py-2 tabular-nums">{formatTime(m.createdAt)}</td>
                      <td className="px-3 py-2 text-right">
                        <div className="flex justify-end gap-2">
                          <button type="button" className={QUIET_BUTTON} onClick={() => setParam("preview", m.id)}>
                            Preview
                          </button>
                          {m.status === "queued" && (
                            <button
                              type="button"
                              className={PRIMARY_BUTTON}
                              disabled={busy !== null}
                              onClick={() => void approveOne(m)}
                            >
                              {busy === m.id ? "Sending…" : "Approve"}
                            </button>
                          )}
                        </div>
                      </td>
                    </tr>
                  ))}
                  {emails.length === 0 && (
                    <tr>
                      <td colSpan={7} className="px-3 py-6 text-center text-[var(--text-secondary)]">
                        No emails here. The segment job queues new ones each night at 03:00 UTC.
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          )
        )}
        {previewId && <PreviewPanel id={previewId} onClose={() => setParam("preview", null)} />}
      </div>
      {broadcastOpen && (
        <BroadcastDialog
          onClose={() => setBroadcastOpen(false)}
          onQueued={(k) => {
            setBroadcastOpen(false);
            setParams(new URLSearchParams({ kind: k }), { replace: true });
          }}
        />
      )}
    </div>
  );
}
