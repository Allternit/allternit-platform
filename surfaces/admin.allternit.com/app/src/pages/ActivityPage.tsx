import React, { useCallback, useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { errorText, useApi } from "@/lib/api";
import { segmentLabel, SEGMENT_TONE } from "@/lib/format";
import { CARD, ErrorLine, PageHeader, QUIET_BUTTON, Skeleton, Stat, TABLE_HEAD } from "@/components/ui";

// GET /api/v1/admin/segments (CONTRACT.md §7-§8).
interface SegmentsResponse {
  segments: Array<{ id: string; label?: string | null; count: number }>;
  topEvents7d: Array<{ event: string; count: number }>;
  activeUsers: { d1: number; d7: number; d30: number };
}

export function ActivityPage() {
  const api = useApi();
  const [data, setData] = useState<SegmentsResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [running, setRunning] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      setData(await api<SegmentsResponse>("/api/v1/admin/segments"));
    } catch (e) {
      setError(errorText(e, "Unable to load activity"));
    } finally {
      setLoading(false);
    }
  }, [api]);

  useEffect(() => {
    void load();
  }, [load]);

  // The nightly job runs at 03:00 UTC; this runs it now. It queues emails but never sends one.
  const runNow = async () => {
    setRunning(true);
    setError(null);
    setNotice(null);
    try {
      await api("/api/v1/admin/segments/run", { method: "POST", body: {} });
      setNotice("Segments recomputed. New emails, if any, are waiting on the Emails page.");
      await load();
    } catch (e) {
      setError(errorText(e, "Unable to run the segment job"));
    } finally {
      setRunning(false);
    }
  };

  const topMax = Math.max(1, ...(data?.topEvents7d ?? []).map((e) => e.count));

  return (
    <div className="space-y-5">
      <PageHeader
        title="Activity"
        subtitle="Who is active, which segments they fall in, and what people use most this week."
        onRefresh={() => void load()}
        loading={loading}
      >
        <button type="button" className={QUIET_BUTTON} onClick={() => void runNow()} disabled={running}>
          {running ? "Running…" : "Run segments now"}
        </button>
      </PageHeader>

      <ErrorLine message={error} />
      {notice && <p className="text-[13px] text-[var(--status-success)]">{notice}</p>}

      {loading && !data ? (
        <Skeleton lines={6} />
      ) : (
        data && (
          <>
            <div className="grid grid-cols-3 gap-3">
              <Stat label="Active today" value={data.activeUsers.d1} />
              <Stat label="Active 7 days" value={data.activeUsers.d7} />
              <Stat label="Active 30 days" value={data.activeUsers.d30} />
            </div>

            <div className="grid gap-4 lg:grid-cols-2">
              <section className="space-y-2">
                <h2 className="text-[15px] font-semibold">Segments</h2>
                <div className={`${CARD} overflow-hidden`}>
                  <table className="w-full text-left text-[13px]">
                    <thead className={TABLE_HEAD}>
                      <tr>
                        <th className="px-3 py-2 font-medium">Segment</th>
                        <th className="px-3 py-2 text-right font-medium">People</th>
                      </tr>
                    </thead>
                    <tbody>
                      {data.segments.map((s) => (
                        <tr key={s.id} className="border-t border-[var(--border-subtle)]">
                          <td className="px-3 py-2">
                            <Link
                              to={`/customers?filter=segment:${encodeURIComponent(s.id)}`}
                              className={`hover:underline ${SEGMENT_TONE[s.id] ?? ""}`}
                            >
                              {s.label || segmentLabel(s.id)}
                            </Link>
                          </td>
                          <td className="px-3 py-2 text-right tabular-nums">{s.count}</td>
                        </tr>
                      ))}
                      {data.segments.length === 0 && (
                        <tr>
                          <td colSpan={2} className="px-3 py-6 text-center text-[var(--text-secondary)]">
                            No segments yet. The job runs nightly at 03:00 UTC.
                          </td>
                        </tr>
                      )}
                    </tbody>
                  </table>
                </div>
              </section>

              <section className="space-y-2">
                <h2 className="text-[15px] font-semibold">Top events, last 7 days</h2>
                <div className={`${CARD} space-y-2 p-3`}>
                  {data.topEvents7d.map((e) => (
                    <div key={e.event} className="grid grid-cols-[160px_1fr_56px] items-center gap-3 text-[12px]">
                      <span className="truncate font-mono">{e.event}</span>
                      <span className="h-2 rounded bg-[var(--bg-tertiary)]">
                        <span
                          className="block h-2 rounded bg-[var(--text-secondary)]"
                          style={{ width: `${Math.round((e.count / topMax) * 100)}%` }}
                        />
                      </span>
                      <span className="text-right tabular-nums">{e.count.toLocaleString()}</span>
                    </div>
                  ))}
                  {data.topEvents7d.length === 0 && (
                    <p className="py-4 text-center text-[var(--text-secondary)]">No events recorded this week.</p>
                  )}
                </div>
              </section>
            </div>
          </>
        )
      )}
    </div>
  );
}
