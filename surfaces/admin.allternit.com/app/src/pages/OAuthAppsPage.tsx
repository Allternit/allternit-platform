import React, { useCallback, useEffect, useState } from "react";
import { errorText, useApi } from "@/lib/api";
import { formatDate } from "@/lib/format";
import { CARD, ErrorLine, PRIMARY_BUTTON, PageHeader, QUIET_BUTTON, Skeleton } from "@/components/ui";

// Review queue for "Sign in with Allternit" apps. Port of the console's AdminOAuthAppsPage
// (GET /api/v1/admin/oauth-apps?state=in_review, POST .../:id/approve|suspend).

type OAuthAppState = "testing" | "in_review" | "live" | "suspended";

interface OAuthApp {
  id: string;
  client_id: string;
  name: string;
  homepage_url: string | null;
  privacy_url: string | null;
  client_type: string;
  state: OAuthAppState;
  scopes: string[];
  created_at: string;
  redirect_uris: string[];
}

const STATE_LABEL: Record<OAuthAppState, string> = {
  testing: "Testing",
  in_review: "In review",
  live: "Live",
  suspended: "Suspended",
};

const STATE_CLASS: Record<OAuthAppState, string> = {
  testing: "bg-[var(--bg-tertiary)] text-[var(--text-secondary)]",
  in_review: "bg-[var(--accent-highlight-subtle)] text-[var(--accent-highlight)]",
  live: "bg-[var(--bg-tertiary)] text-[var(--status-success)]",
  suspended: "bg-[var(--bg-tertiary)] text-[var(--status-error)]",
};

export function OAuthAppsPage() {
  const api = useApi();
  const [apps, setApps] = useState<OAuthApp[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);

  const load = useCallback(async () => {
    setError(null);
    try {
      const res = await api<{ data: OAuthApp[] } | OAuthApp[]>("/api/v1/admin/oauth-apps?state=in_review");
      setApps(Array.isArray(res) ? res : res.data ?? []);
    } catch (err) {
      setApps([]);
      setError(errorText(err, "Unable to load apps in review"));
    }
  }, [api]);

  useEffect(() => {
    void load();
  }, [load]);

  const decide = async (app: OAuthApp, action: "approve" | "suspend") => {
    setBusyId(app.id);
    setError(null);
    try {
      await api(`/api/v1/admin/oauth-apps/${encodeURIComponent(app.id)}/${action}`, { method: "POST", body: {} });
      setApps((c) => (c ?? []).filter((a) => a.id !== app.id));
    } catch (err) {
      setError(errorText(err, `Unable to ${action} ${app.name}`));
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="space-y-5">
      <PageHeader title="OAuth apps" subtitle="Sign in with Allternit apps waiting for approval to go live." onRefresh={() => void load()} />
      <ErrorLine message={error} />
      {apps === null ? (
        <Skeleton lines={2} />
      ) : apps.length === 0 ? (
        <div className={`${CARD} p-6 text-center`}>
          <div className="font-medium">Nothing in review</div>
          <div className="mt-1 text-[var(--text-secondary)]">Apps that developers submit for review show up here.</div>
        </div>
      ) : (
        <ul className="m-0 list-none space-y-3 p-0">
          {apps.map((a) => (
            <li key={a.id} className={`${CARD} flex flex-wrap items-start justify-between gap-3 p-4`}>
              <div className="min-w-0 text-[13px]">
                <div className="flex items-center gap-2">
                  <span className="font-semibold">{a.name}</span>
                  <span className={`inline-flex items-center rounded-md px-1.5 py-0.5 text-[11px] font-medium ${STATE_CLASS[a.state] ?? ""}`}>
                    {STATE_LABEL[a.state] ?? a.state}
                  </span>
                </div>
                <div className="mt-1 text-[var(--text-secondary)]">
                  <code>{a.client_id}</code> · {a.client_type} · created {formatDate(a.created_at)}
                </div>
                <div className="mt-1 break-all text-[var(--text-secondary)]">Scopes: {a.scopes.join(", ") || "none"}</div>
                {a.homepage_url && <div className="mt-1 break-all text-[var(--text-secondary)]">{a.homepage_url}</div>}
                {a.privacy_url && <div className="break-all text-[var(--text-secondary)]">{a.privacy_url}</div>}
                <div className="mt-1 break-all text-[var(--text-tertiary)]">Redirects: {a.redirect_uris.join(", ")}</div>
              </div>
              <div className="flex gap-2">
                <button type="button" disabled={busyId === a.id} onClick={() => void decide(a, "approve")} className={PRIMARY_BUTTON}>
                  Approve
                </button>
                <button type="button" disabled={busyId === a.id} onClick={() => void decide(a, "suspend")} className={QUIET_BUTTON}>
                  Suspend
                </button>
              </div>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
