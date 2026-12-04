import React, { useState } from "react";
import { errorText, useApi } from "@/lib/api";
import { CARD, INPUT, PRIMARY_BUTTON, QUIET_BUTTON } from "@/components/ui";

// POST /api/v1/admin/emails/broadcast (CONTRACT.md §10). It only queues rows (one per person,
// claim-once); nothing sends until the rows are approved on the Emails page.

const KINDS = [{ value: "thanks_survey", label: "Thanks + survey", defaultRef: "2026-12" }];
const AUDIENCES = [
  { value: "all_signups", label: "Everyone who signed up (free and paying)" },
  { value: "paying", label: "Paying customers" },
  { value: "newsletter", label: "Newsletter subscribers" },
];

/** The count of rows the broadcast queued, from whichever field the server returns. */
function countFrom(res: Record<string, any>): { queued: number | null; skipped: number | null } {
  const queued =
    res.queued ?? res.queuedCount ?? res.count ?? res.inserted ?? (Array.isArray(res.ids) ? res.ids.length : null) ?? (Array.isArray(res.emails) ? res.emails.length : null);
  return { queued: typeof queued === "number" ? queued : null, skipped: typeof res.skipped === "number" ? res.skipped : null };
}

export function BroadcastDialog({ onClose, onQueued }: { onClose: () => void; onQueued: (kind: string) => void }) {
  const api = useApi();
  const [kind, setKind] = useState(KINDS[0].value);
  const [ref, setRef] = useState(KINDS[0].defaultRef);
  const [audience, setAudience] = useState("all_signups");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [result, setResult] = useState<{ queued: number | null; skipped: number | null } | null>(null);

  const queue = async () => {
    setBusy(true);
    setErr(null);
    try {
      const res = await api<Record<string, any>>("/api/v1/admin/emails/broadcast", {
        method: "POST",
        body: { kind, ref: ref.trim(), audience },
      });
      setResult(countFrom(res ?? {}));
    } catch (e) {
      setErr(errorText(e, "Unable to queue the broadcast"));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="New broadcast"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
      onKeyDown={(e) => {
        if (e.key === "Escape") onClose();
      }}
    >
      <div className={`${CARD} w-full max-w-md space-y-3 bg-[var(--bg-primary)] p-5 text-[13px]`}>
        <h2 className="text-[16px] font-semibold">New broadcast</h2>
        {result ? (
          <>
            <p>
              Queued {result.queued ?? "the"} email{result.queued === 1 ? "" : "s"}
              {result.skipped ? `, skipped ${result.skipped} (tips email off)` : ""}. Nothing has been sent.
            </p>
            <p className="text-[var(--text-secondary)]">Preview one, then approve them in a batch. Sends go out at 1 per second.</p>
            <div className="flex justify-end gap-2">
              <button type="button" className={QUIET_BUTTON} onClick={onClose}>
                Close
              </button>
              <button type="button" className={PRIMARY_BUTTON} onClick={() => onQueued(kind)}>
                Show the queued emails
              </button>
            </div>
          </>
        ) : (
          <>
            <label className="block">
              <span className="text-[12px] text-[var(--text-secondary)]">Email</span>
              <select
                className={`${INPUT} mt-1 w-full py-1.5`}
                value={kind}
                onChange={(e) => {
                  setKind(e.target.value);
                  setRef(KINDS.find((k) => k.value === e.target.value)?.defaultRef ?? "");
                }}
              >
                {KINDS.map((k) => (
                  <option key={k.value} value={k.value}>
                    {k.label}
                  </option>
                ))}
              </select>
            </label>
            <label className="block">
              <span className="text-[12px] text-[var(--text-secondary)]">Period (each person gets it once per period)</span>
              <input className={`${INPUT} mt-1 w-full py-1.5`} value={ref} onChange={(e) => setRef(e.target.value)} />
            </label>
            <fieldset className="space-y-1">
              <legend className="text-[12px] text-[var(--text-secondary)]">Who gets it</legend>
              {AUDIENCES.map((a) => (
                <label key={a.value} className="flex items-center gap-2">
                  <input type="radio" name="audience" value={a.value} checked={audience === a.value} onChange={() => setAudience(a.value)} />
                  {a.label}
                </label>
              ))}
            </fieldset>
            <p className="text-[12px] text-[var(--text-tertiary)]">This queues one row per person. It sends nothing.</p>
            {err && <p className="text-[var(--status-error)]">{err}</p>}
            <div className="flex justify-end gap-2">
              <button type="button" className={QUIET_BUTTON} onClick={onClose} disabled={busy}>
                Cancel
              </button>
              <button type="button" className={PRIMARY_BUTTON} onClick={() => void queue()} disabled={busy || !ref.trim()}>
                {busy ? "Queueing…" : "Queue emails"}
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
