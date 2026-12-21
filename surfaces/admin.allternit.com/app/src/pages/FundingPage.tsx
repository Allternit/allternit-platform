import React, { useCallback, useEffect, useState } from "react";
import { errorText, useApi } from "@/lib/api";
import { formatTime, money } from "@/lib/format";
import { CARD, ErrorLine, INPUT, PageHeader, QUIET_BUTTON, Skeleton, Stat, TABLE_HEAD } from "@/components/ui";

// Port of the console AdminFundingPage. Admin only: prepaid balance at each inference provider vs. what customers
// hold in their wallets. cloud-api returns 403 to non-admins.
// Backed by GET/PUT /api/v1/admin/funding (services/upstream_funding.rs).

interface ProviderFunding {
  provider: string;
  balanceUsd: number | null;
  source: "api" | "manual" | string;
  reserveDays: number;
  floorUsd: number;
  manualBalanceUsd: number | null;
  manualSetAt: string | null;
  burn24hUsd: number;
  lastError: string | null;
  refreshedAt: string | null;
  daysLeft: number | null;
  belowFloor: boolean;
  short: boolean;
  configured: boolean;
}

interface FundingResponse {
  providers: ProviderFunding[];
  upstreamTotalUsd: number;
  walletLiabilityUsd: number;
  coverageRatio: number | null;
  burn24hTotalUsd: number;
}

interface ZeroCostRoute {
  route_id: string;
  provider_id: string;
  billing_class: string;
  eligible: boolean;
  reason: string | null;
  review_expires_at: string;
}

interface ZeroCostResponse {
  policy: string;
  max_company_inference_cost_micro_usd: number;
  allow_paid_fallback: boolean;
  limits: { daily_requests: number; daily_tokens: number };
  routes: ZeroCostRoute[];
  free_keys?: {name: string; enabled: boolean; reason: string; expires: string | null; recent?: {limited: number; other: number} | null}[];
}

interface Draft {
  balanceUsd: string;
  reserveDays: string;
  floorUsd: string;
}

function daysLabel(row: ProviderFunding) {
  if (row.balanceUsd == null) return "—";
  if (row.daysLeft == null) return "No spend";
  return `${row.daysLeft.toFixed(1)} days`;
}

export function FundingPage() {
  const api = useApi();
  const [data, setData] = useState<FundingResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState<Draft>({ balanceUsd: "", reserveDays: "", floorUsd: "" });
  const [saving, setSaving] = useState(false);
  const [zeroCost, setZeroCost] = useState<ZeroCostResponse | null>(null);
  const [zeroCostError, setZeroCostError] = useState<string | null>(null);
  const [zeroCostLoading, setZeroCostLoading] = useState(true);

  const request = useCallback(
    (path: string, init?: { method?: string; body?: unknown }) => api<any>(path, init),
    [api],
  );

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      setData((await request("/api/v1/admin/funding")) as FundingResponse);
    } catch (err) {
      setError(errorText(err, "Unable to load funding"));
    } finally {
      setLoading(false);
    }
  }, [request]);

  const loadZeroCost = useCallback(async () => {
    setZeroCostLoading(true);
    setZeroCostError(null);
    try {
      setZeroCost((await request("/api/v1/admin/zero-cost/routes")) as ZeroCostResponse);
    } catch (err) {
      setZeroCostError(errorText(err, "Unable to load zero-cost routes"));
    } finally {
      setZeroCostLoading(false);
    }
  }, [request]);

  useEffect(() => {
    void load();
    void loadZeroCost();
  }, [load, loadZeroCost]);

  const startEdit = (row: ProviderFunding) => {
    setEditing(row.provider);
    setDraft({
      balanceUsd: "",
      reserveDays: String(row.reserveDays),
      floorUsd: String(row.floorUsd),
    });
  };

  const save = async (provider: string) => {
    setSaving(true);
    setError(null);
    try {
      const body: Record<string, number> = {};
      if (draft.balanceUsd.trim()) body.balanceUsd = Number(draft.balanceUsd);
      if (draft.reserveDays.trim()) body.reserveDays = Math.round(Number(draft.reserveDays));
      if (draft.floorUsd.trim()) body.floorUsd = Number(draft.floorUsd);
      if (Object.values(body).some((value) => !Number.isFinite(value))) throw new Error("Enter numbers only.");
      await request(`/api/v1/admin/funding/${encodeURIComponent(provider)}`, { method: "PUT", body });
      setEditing(null);
      await load();
    } catch (err) {
      setError(errorText(err, "Unable to save"));
    } finally {
      setSaving(false);
    }
  };

  const inputClass = `${INPUT} w-24`;

  return (
    <div className="space-y-6">
      <PageHeader
        title="Funding"
        subtitle="Prepaid balance at each model provider against what customers hold in their wallets. Refreshes every 10 minutes."
        onRefresh={() => void load()}
        loading={loading}
      />

      {data && (
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
          {(
            [
              ["At providers", money(data.upstreamTotalUsd)],
              ["Customers hold", money(data.walletLiabilityUsd)],
              ["Coverage", data.coverageRatio == null ? "—" : `${data.coverageRatio.toFixed(2)}×`],
              ["Spent last 24 h", money(data.burn24hTotalUsd)],
            ] as Array<[string, string]>
          ).map(([label, value]) => (
            <Stat key={label} label={label} value={value} />
          ))}
        </div>
      )}

      <ErrorLine message={error} />

      {loading && !data ? (
        <Skeleton lines={5} />
      ) : (
        data && (
          <div className={`${CARD} overflow-x-auto`}>
            <table className="w-full min-w-[820px] text-left text-[13px]">
              <thead className={TABLE_HEAD}>
                <tr>
                  <th className="px-3 py-2 font-medium">Provider</th>
                  <th className="px-3 py-2 font-medium">Balance</th>
                  <th className="px-3 py-2 font-medium">Last 24 h</th>
                  <th className="px-3 py-2 font-medium">Days left</th>
                  <th className="px-3 py-2 font-medium">Reserve / floor</th>
                  <th className="px-3 py-2 font-medium">Updated</th>
                  <th className="px-3 py-2 font-medium" />
                </tr>
              </thead>
              <tbody>
                {data.providers.map((row) => (
                  <tr key={row.provider} className="border-t border-[var(--border-subtle)] align-top text-[var(--text-primary)]">
                    <td className="px-3 py-2">
                      <div className="font-medium">{row.provider}</div>
                      <div className="text-[12px] text-[var(--text-secondary)]">
                        {row.source === "api" ? "Read from provider" : "Entered by hand"}
                        {!row.configured && " · no key here"}
                      </div>
                    </td>
                    <td className="px-3 py-2 tabular-nums">
                      {editing === row.provider ? (
                        <input
                          aria-label={`${row.provider} balance now (USD)`}
                          className={inputClass}
                          inputMode="decimal"
                          placeholder={row.balanceUsd == null ? "0.00" : row.balanceUsd.toFixed(2)}
                          value={draft.balanceUsd}
                          onChange={(e) => setDraft({ ...draft, balanceUsd: e.target.value })}
                        />
                      ) : (
                        <span className={row.short ? "text-[var(--status-error)]" : undefined}>{money(row.balanceUsd)}</span>
                      )}
                      {row.belowFloor && editing !== row.provider && (
                        <div className="text-[12px] text-[var(--status-error)]">Below floor, routed around</div>
                      )}
                      {row.lastError && (
                        <div className="text-[12px] text-[var(--status-error)]" title={row.lastError}>
                          Last refresh failed
                        </div>
                      )}
                    </td>
                    <td className="px-3 py-2 tabular-nums">{money(row.burn24hUsd)}</td>
                    <td className="px-3 py-2 tabular-nums">{daysLabel(row)}</td>
                    <td className="px-3 py-2 tabular-nums">
                      {editing === row.provider ? (
                        <div className="flex gap-2">
                          <input
                            aria-label={`${row.provider} reserve days`}
                            className={inputClass}
                            inputMode="numeric"
                            value={draft.reserveDays}
                            onChange={(e) => setDraft({ ...draft, reserveDays: e.target.value })}
                          />
                          <input
                            aria-label={`${row.provider} floor (USD)`}
                            className={inputClass}
                            inputMode="decimal"
                            value={draft.floorUsd}
                            onChange={(e) => setDraft({ ...draft, floorUsd: e.target.value })}
                          />
                        </div>
                      ) : (
                        `${row.reserveDays} days / ${money(row.floorUsd)}`
                      )}
                    </td>
                    <td className="px-3 py-2 text-[var(--text-secondary)]">{formatTime(row.refreshedAt)}</td>
                    <td className="px-3 py-2 text-right">
                      {editing === row.provider ? (
                        <div className="flex justify-end gap-2">
                          <button type="button" className={QUIET_BUTTON} onClick={() => setEditing(null)} disabled={saving}>
                            Cancel
                          </button>
                          <button type="button" className={QUIET_BUTTON} onClick={() => void save(row.provider)} disabled={saving}>
                            {saving ? "Saving…" : "Save"}
                          </button>
                        </div>
                      ) : (
                        <button type="button" className={QUIET_BUTTON} onClick={() => startEdit(row)}>
                          Edit
                        </button>
                      )}
                    </td>
                  </tr>
                ))}
                {data.providers.length === 0 && (
                  <tr>
                    <td colSpan={7} className="px-3 py-6 text-center text-[var(--text-secondary)]">
                      No provider balances yet. The first refresh runs when cloud-api starts.
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
          </div>
        )
      )}

      <div className="space-y-3">
        <div>
          <h2 className="text-[18px] font-semibold text-[var(--text-primary)]">Zero-cost routes</h2>
          <p className="mt-1 text-[13px] text-[var(--text-secondary)]">
            Routes a zero-cost request may use today. Paid fallback is off.
            {zeroCost &&
              ` Daily limits: ${zeroCost.limits.daily_requests.toLocaleString()} requests, ${zeroCost.limits.daily_tokens.toLocaleString()} tokens.`}
          </p>
        </div>

        {zeroCost?.free_keys?.length ? <div className="mb-4 text-[13px]">
          <strong>Personal free keys</strong>
          {zeroCost.free_keys.map(p => <div key={p.name} className="mt-2">
            <p>{p.name} · {p.enabled ? "Subject to account and region checks · review expires " + p.expires : p.reason}</p>
            <p className="text-[12px]">{p.recent
              ? `Last 24 hours · ${p.recent.limited} provider rate limits · ${p.recent.other} other HTTP errors`
              : "Provider error counts unavailable"}</p>
          </div>)}
        </div> : null}
        {zeroCostError && <p className="text-[13px] text-[var(--status-error)]">{zeroCostError}</p>}

        {zeroCostLoading && !zeroCost ? (
          <Skeleton lines={3} />
        ) : (
          zeroCost && (
            <div className="overflow-x-auto rounded-xl border border-[var(--border-subtle)]">
              <table className="w-full min-w-[820px] text-left text-[13px]">
                <thead className="bg-[var(--bg-secondary)] text-[11px] uppercase tracking-[0.08em] text-[var(--text-tertiary)]">
                  <tr>
                    <th className="px-3 py-2 font-medium">Route</th>
                    <th className="px-3 py-2 font-medium">Class</th>
                    <th className="px-3 py-2 font-medium">Eligible</th>
                    <th className="px-3 py-2 font-medium">Reason</th>
                    <th className="px-3 py-2 font-medium">Review expires</th>
                  </tr>
                </thead>
                <tbody>
                  {zeroCost.routes.map((route) => (
                    <tr key={route.route_id} className="border-t border-[var(--border-subtle)] align-top text-[var(--text-primary)]">
                      <td className="px-3 py-2">
                        <div className="font-medium">{route.route_id}</div>
                        <div className="text-[12px] text-[var(--text-secondary)]">{route.provider_id}</div>
                      </td>
                      <td className="px-3 py-2">{route.billing_class}</td>
                      <td className="px-3 py-2">
                        <span className={route.eligible ? undefined : "text-[var(--status-error)]"}>
                          {route.eligible ? "Yes" : "No"}
                        </span>
                      </td>
                      <td className="px-3 py-2 text-[var(--text-secondary)]">{route.reason ?? "—"}</td>
                      <td className="px-3 py-2 tabular-nums text-[var(--text-secondary)]">{route.review_expires_at}</td>
                    </tr>
                  ))}
                  {zeroCost.routes.length === 0 && (
                    <tr>
                      <td colSpan={5} className="px-3 py-6 text-center text-[var(--text-secondary)]">
                        No routes registered.
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          )
        )}
      </div>
    </div>
  );
}
