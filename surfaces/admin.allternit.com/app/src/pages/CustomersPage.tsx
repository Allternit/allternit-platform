import React, { useCallback, useEffect, useMemo, useState } from "react";
import { Link, useNavigate, useSearchParams } from "react-router-dom";
import { useApi, errorText } from "@/lib/api";
import { formatDate, relativeTime, segmentLabel, SEGMENT_TONE, emailKindLabel } from "@/lib/format";
import {
  billedByLabel,
  isPaying,
  planLabel,
  usesMost,
  type CustomerRow,
  type CustomersResponse,
} from "@/lib/customers";
import { CARD, Chip, ErrorLine, INPUT, PageHeader, QUIET_BUTTON, Skeleton, TABLE_HEAD } from "@/components/ui";

// Everyone who signed up (Clerk), their plan (Stripe/Apple/Google), cloud computer, the emails we
// sent them, and (CONTRACT.md §7) when they were last active, what they use most and their segments.

function OpenResearchCell({
  row,
  onSet,
}: {
  row: CustomerRow;
  onSet: (userId: string, enabled: boolean, contractRef: string, note: string) => Promise<void>;
}) {
  const current = row.open_research;
  const enabled = current?.enabled === true;
  const [open, setOpen] = useState(false);
  const [contractRef, setContractRef] = useState("");
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const ref = contractRef.trim();
  const customer = row.email ?? row.userId;

  async function submit(next: boolean) {
    setBusy(true);
    setErr(null);
    try {
      await onSet(row.userId, next, next ? ref : current?.contract_ref ?? "", note.trim());
      setOpen(false);
      setNote("");
    } catch (e) {
      setErr(errorText(e, "Unable to update Open Research"));
    } finally {
      setBusy(false);
    }
  }

  return (
    // The row opens the person; clicks in this cell stay here.
    <div className="space-y-1" onClick={(e) => e.stopPropagation()}>
      <div className="text-[12px]">
        {enabled ? "On" : "Off"}
        {enabled && current?.contract_ref ? ` · ${current.contract_ref}` : ""}
        {enabled && current?.set_at ? ` · ${formatDate(current.set_at)}` : ""}
      </div>
      <button
        type="button"
        className={QUIET_BUTTON}
        onClick={() => (enabled ? void submit(false) : setOpen(true))}
        disabled={busy}
        aria-label={`${enabled ? "Turn off" : "Turn on"} Open Research for ${customer}`}
      >
        {enabled ? "Turn off" : "Turn on"}
      </button>
      {err && !open && <p className="text-[12px] text-[var(--status-error)]">{err}</p>}
      {open && (
        <div
          role="dialog"
          aria-modal="true"
          aria-label="Turn on Open Research"
          className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
          onKeyDown={(e) => {
            if (e.key === "Escape") setOpen(false);
          }}
        >
          <div className={`${CARD} w-full max-w-md space-y-3 bg-[var(--bg-primary)] p-5 text-[13px]`}>
            <h2 className="text-[16px] font-semibold">Turn on Open Research for {customer}?</h2>
            <p className="text-[var(--text-secondary)]">
              This changes what the customer can buy: research models become available to their account. Only turn it on
              once a signed agreement is on file.
            </p>
            <label className="block">
              <span className="text-[12px] text-[var(--text-secondary)]">Contract reference (required)</span>
              <input
                autoFocus
                value={contractRef}
                onChange={(e) => setContractRef(e.target.value)}
                placeholder="OR-2026-001"
                className={`${INPUT} mt-1 w-full py-1.5`}
              />
            </label>
            <label className="block">
              <span className="text-[12px] text-[var(--text-secondary)]">Note</span>
              <input value={note} onChange={(e) => setNote(e.target.value)} className={`${INPUT} mt-1 w-full py-1.5`} />
            </label>
            {err && <p className="text-[var(--status-error)]">{err}</p>}
            <div className="flex justify-end gap-2">
              <button type="button" className={QUIET_BUTTON} onClick={() => setOpen(false)} disabled={busy}>
                Cancel
              </button>
              <button type="button" className={QUIET_BUTTON} onClick={() => void submit(true)} disabled={busy || !ref}>
                {busy ? "Saving…" : "Turn on"}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

export function SegmentTags({ segments }: { segments?: string[] }) {
  if (!segments?.length) return <span className="text-[var(--text-tertiary)]">—</span>;
  return (
    <span className="flex flex-wrap gap-x-2">
      {segments.map((s) => (
        <span key={s} className={SEGMENT_TONE[s] ?? "text-[var(--text-secondary)]"}>
          {segmentLabel(s)}
        </span>
      ))}
    </span>
  );
}

export function CustomersPage() {
  const api = useApi();
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  const filter = params.get("filter") ?? "all"; // all | paying | free | segment:<id>
  const [data, setData] = useState<CustomersResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [query, setQuery] = useState("");

  const setFilter = (value: string) => {
    const next = new URLSearchParams(params);
    if (value === "all") next.delete("filter");
    else next.set("filter", value);
    setParams(next, { replace: true });
  };

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      setData(await api<CustomersResponse>("/api/v1/admin/customers"));
    } catch (err) {
      setError(errorText(err, "Unable to load customers"));
    } finally {
      setLoading(false);
    }
  }, [api]);

  useEffect(() => {
    void load();
  }, [load]);

  const setOpenResearch = useCallback(
    async (userId: string, enabled: boolean, contractRef: string, note: string) => {
      const payload = await api<{ enabled?: boolean; contract_ref?: string; set_at?: string }>(
        `/api/v1/admin/open-lane/${encodeURIComponent(userId)}/research`,
        { method: "PUT", body: { enabled, contract_ref: contractRef, note } },
      );
      setData((prev) =>
        prev
          ? {
              ...prev,
              customers: prev.customers.map((c) =>
                c.userId === userId
                  ? {
                      ...c,
                      open_research: {
                        enabled: payload.enabled ?? enabled,
                        contract_ref: payload.contract_ref ?? contractRef,
                        set_at: payload.set_at ?? new Date().toISOString(),
                      },
                    }
                  : c,
              ),
            }
          : prev,
      );
    },
    [api],
  );

  // One chip per segment that has people in it, with counts from the rows.
  const segmentCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const row of data?.customers ?? []) for (const s of row.segments ?? []) counts.set(s, (counts.get(s) ?? 0) + 1);
    return [...counts.entries()].sort((a, b) => b[1] - a[1]);
  }, [data]);

  const rows = useMemo(() => {
    let all = data?.customers ?? [];
    if (filter === "paying") all = all.filter(isPaying);
    else if (filter === "free") all = all.filter((row) => !isPaying(row));
    else if (filter.startsWith("segment:")) {
      const id = filter.slice("segment:".length);
      all = all.filter((row) => row.segments?.includes(id));
    }
    const q = query.trim().toLowerCase();
    if (q) all = all.filter((row) => `${row.email ?? ""} ${row.name ?? ""} ${row.userId}`.toLowerCase().includes(q));
    return all;
  }, [data, filter, query]);

  return (
    <div className="space-y-5">
      <PageHeader
        title="Customers"
        subtitle="Everyone who signed up: plan, last activity, what they use most, segments and the emails we sent."
        onRefresh={() => void load()}
        loading={loading}
      />

      {data && (
        <div className="flex flex-wrap items-center gap-2">
          <Chip active={filter === "all"} onClick={() => setFilter("all")}>All · {data.totalSignups}</Chip>
          <Chip active={filter === "paying"} onClick={() => setFilter("paying")}>Paying · {data.paying}</Chip>
          <Chip active={filter === "free"} onClick={() => setFilter("free")}>Free · {data.totalSignups - data.paying}</Chip>
          {segmentCounts.map(([id, count]) => (
            <Chip key={id} active={filter === `segment:${id}`} onClick={() => setFilter(`segment:${id}`)}>
              {segmentLabel(id)} · {count}
            </Chip>
          ))}
          <input
            type="search"
            aria-label="Search customers"
            placeholder="Search email or name"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            className={`${INPUT} ml-auto w-56 py-1.5`}
          />
        </div>
      )}

      <ErrorLine message={error} />

      {loading && !data ? (
        <Skeleton lines={6} />
      ) : (
        data && (
          <div className={`${CARD} overflow-x-auto`}>
            <table className="w-full min-w-[1100px] text-left text-[13px]">
              <thead className={TABLE_HEAD}>
                <tr>
                  {["Customer", "Plan", "Last active", "Uses most", "Segment", "Signed up", "Billed by", "Cloud computer", "Emails sent", "Open Research"].map((h) => (
                    <th key={h} className="px-3 py-2 font-medium">
                      {h}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {rows.map((row) => (
                  <tr
                    key={row.userId}
                    onClick={() => navigate(`/customers/${encodeURIComponent(row.userId)}`)}
                    className="cursor-pointer border-t border-[var(--border-subtle)] align-top hover:bg-[var(--surface-hover)]"
                  >
                    <td className="px-3 py-2">
                      <Link
                        to={`/customers/${encodeURIComponent(row.userId)}`}
                        onClick={(e) => e.stopPropagation()}
                        className="hover:underline"
                      >
                        {row.email ?? row.userId}
                      </Link>
                      {row.name && <div className="text-[12px] text-[var(--text-secondary)]">{row.name}</div>}
                    </td>
                    <td className="px-3 py-2">
                      {row.stripeCustomerId ? (
                        <a
                          href={`https://dashboard.stripe.com/customers/${row.stripeCustomerId}`}
                          target="_blank"
                          rel="noopener noreferrer"
                          onClick={(e) => e.stopPropagation()}
                          className="underline decoration-[var(--border-default)] underline-offset-2"
                        >
                          {planLabel(row)}
                        </a>
                      ) : (
                        planLabel(row)
                      )}
                    </td>
                    <td className="px-3 py-2 tabular-nums" title={row.lastActiveAt ?? undefined}>
                      {relativeTime(row.lastActiveAt)}
                      {row.lastSurface && <div className="text-[12px] text-[var(--text-tertiary)]">{row.lastSurface}</div>}
                    </td>
                    <td className="px-3 py-2 text-[var(--text-secondary)]">{usesMost(row)}</td>
                    <td className="px-3 py-2">
                      <SegmentTags segments={row.segments} />
                    </td>
                    <td className="px-3 py-2 tabular-nums">{formatDate(row.signedUpAt)}</td>
                    <td className="px-3 py-2">{billedByLabel(row)}</td>
                    <td className="px-3 py-2">{row.computerStatus ?? "—"}</td>
                    <td className="px-3 py-2 text-[var(--text-secondary)]">
                      {row.emailsSent.length ? row.emailsSent.map(emailKindLabel).join(", ") : "—"}
                    </td>
                    <td className="px-3 py-2">
                      <OpenResearchCell row={row} onSet={setOpenResearch} />
                    </td>
                  </tr>
                ))}
                {rows.length === 0 && (
                  <tr>
                    <td colSpan={10} className="px-3 py-6 text-center text-[var(--text-secondary)]">
                      No customers here.
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
          </div>
        )
      )}
    </div>
  );
}
