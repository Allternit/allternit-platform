import React, { useCallback, useEffect, useState } from "react";
import { Link, useParams } from "react-router-dom";
import { useApi, errorText } from "@/lib/api";
import { emailKindLabel, formatDate, formatTime, relativeTime } from "@/lib/format";
import { planLabel, usesMost, type CustomerRow, type CustomersResponse } from "@/lib/customers";
import { STATUS_TONE, statusLabel, type AdminEmail, type EmailsResponse } from "@/lib/emails";
import { CARD, ErrorLine, QUIET_BUTTON, Skeleton, TABLE_HEAD } from "@/components/ui";
import { SegmentTags } from "@/pages/CustomersPage";
import { answerText, listOf, toResponse, toSurvey, type Survey, type SurveyResponse } from "@/lib/surveys";

interface ActivityEvent {
  event: string;
  surface: string | null;
  props: Record<string, unknown> | null;
  at: string;
}

const PAGE = 200;

function dayLabel(at: string) {
  const d = new Date(at);
  if (Number.isNaN(d.getTime())) return "";
  const today = new Date();
  const yesterday = new Date(today.getTime() - 86400000);
  if (d.toDateString() === today.toDateString()) return "Today";
  if (d.toDateString() === yesterday.toDateString()) return "Yesterday";
  return d.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

/** Props carry names, counts and fixed ids only (CONTRACT.md §1), so they can be shown as written. */
function propsLine(props: ActivityEvent["props"]) {
  if (!props) return "";
  return Object.entries(props)
    .filter(([, v]) => v !== null && v !== undefined && v !== "")
    .map(([k, v]) => `${k}=${typeof v === "object" ? JSON.stringify(v) : String(v)}`)
    .join(" ");
}

export function PersonPage() {
  const { userId = "" } = useParams();
  const api = useApi();
  const [person, setPerson] = useState<CustomerRow | null | undefined>(undefined);
  const [events, setEvents] = useState<ActivityEvent[] | null>(null);
  const [more, setMore] = useState(false);
  const [emails, setEmails] = useState<AdminEmail[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [timelineError, setTimelineError] = useState<string | null>(null);
  const [loadingMore, setLoadingMore] = useState(false);
  const [answers, setAnswers] = useState<Array<{ survey: Survey; response: SurveyResponse }> | null>(null);

  const load = useCallback(async () => {
    setError(null);
    setTimelineError(null);
    // The customers list is the one source for a person's facts; there is no per-user route.
    const customers = api<CustomersResponse>("/api/v1/admin/customers")
      .then((d) => setPerson(d.customers.find((c) => c.userId === userId) ?? null))
      .catch((e) => setError(errorText(e, "Unable to load this customer")));
    const timeline = api<{ events: ActivityEvent[] }>(
      `/api/v1/admin/activity?user_id=${encodeURIComponent(userId)}&limit=${PAGE}`,
    )
      .then((d) => {
        setEvents(d.events ?? []);
        setMore((d.events ?? []).length === PAGE);
      })
      .catch((e) => {
        setEvents([]);
        setTimelineError(errorText(e, "Unable to load activity"));
      });
    // The emails route has no user filter; read the recent ones and keep this person's.
    const mail = api<EmailsResponse>("/api/v1/admin/emails?limit=500")
      .then((d) => setEmails((d.emails ?? []).filter((m) => m.userId === userId)))
      .catch(() => setEmails([]));
    // Survey answers: there is no per-user route, so read each survey's responses and keep this person's.
    const surveyAnswers = api<any>("/api/v1/admin/surveys")
      .then(async (res) => {
        const surveys = listOf(res, "surveys").map(toSurvey);
        const found = await Promise.all(
          surveys.map(async (survey) => {
            const r = await api<any>(`/api/v1/admin/surveys/${encodeURIComponent(survey.id)}/responses`).catch(() => []);
            const response = listOf(r, "responses").map(toResponse).find((x) => x.userId === userId);
            return response ? { survey, response } : null;
          }),
        );
        setAnswers(found.filter((x): x is { survey: Survey; response: SurveyResponse } => x !== null));
      })
      .catch(() => setAnswers([]));
    await Promise.all([customers, timeline, mail, surveyAnswers]);
  }, [api, userId]);

  useEffect(() => {
    void load();
  }, [load]);

  const loadOlder = async () => {
    const last = events?.[events.length - 1];
    if (!last) return;
    setLoadingMore(true);
    try {
      const d = await api<{ events: ActivityEvent[] }>(
        `/api/v1/admin/activity?user_id=${encodeURIComponent(userId)}&limit=${PAGE}&before=${encodeURIComponent(last.at)}`,
      );
      setEvents((prev) => [...(prev ?? []), ...(d.events ?? [])]);
      setMore((d.events ?? []).length === PAGE);
    } catch (e) {
      setTimelineError(errorText(e, "Unable to load older activity"));
    } finally {
      setLoadingMore(false);
    }
  };

  let lastDay = "";
  return (
    <div className="space-y-5">
      <Link to="/customers" className="text-[12px] text-[var(--text-secondary)] underline">
        Back to Customers
      </Link>
      <ErrorLine message={error} />
      {person === undefined && !error ? (
        <Skeleton lines={3} />
      ) : person === null ? (
        <p className="text-[var(--text-secondary)]">No customer with id {userId}.</p>
      ) : (
        person && (
          <>
            <div>
              <h1 className="text-[22px] font-bold">{person.email ?? person.userId}</h1>
              <p className="mt-1 text-[12px] text-[var(--text-tertiary)]">
                {person.name ? `${person.name} · ` : ""}
                <code>{person.userId}</code> · signed up {formatDate(person.signedUpAt)}
              </p>
            </div>
            <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
              {(
                [
                  ["Plan", planLabel(person)],
                  ["Last active", `${relativeTime(person.lastActiveAt)}${person.lastSurface ? ` · ${person.lastSurface}` : ""}`],
                  ["Uses most (7 days)", usesMost(person)],
                  ["Segment", <SegmentTags key="s" segments={person.segments} />],
                  ["Cloud computer", person.computerStatus ?? "—"],
                  [
                    "Newsletter",
                    person.newsletter == null
                      ? "—"
                      : person.newsletter
                        ? `Subscribed${person.newsletterOptedInAt ? ` · ${formatDate(person.newsletterOptedInAt)}` : ""}`
                        : "Not subscribed",
                  ],
                  ["Open Research", person.open_research?.enabled ? `On${person.open_research.contract_ref ? ` · ${person.open_research.contract_ref}` : ""}` : "Off"],
                ] as Array<[string, React.ReactNode]>
              ).map(([k, v]) => (
                <div key={k} className={`${CARD} p-3`}>
                  <div className="text-[11px] uppercase tracking-[0.08em] text-[var(--text-tertiary)]">{k}</div>
                  <div className="pt-1 font-medium">{v}</div>
                </div>
              ))}
            </div>
            {person.stripeCustomerId && (
              <a
                className={QUIET_BUTTON}
                href={`https://dashboard.stripe.com/customers/${person.stripeCustomerId}`}
                target="_blank"
                rel="noopener noreferrer"
              >
                Open in Stripe
              </a>
            )}
          </>
        )
      )}

      <section className="space-y-2">
        <h2 className="text-[15px] font-semibold">Timeline</h2>
        <ErrorLine message={timelineError} />
        {events === null ? (
          <Skeleton lines={6} />
        ) : events.length === 0 ? (
          !timelineError && <p className="text-[var(--text-secondary)]">No activity recorded yet.</p>
        ) : (
          <div className={`${CARD} space-y-1 p-3 font-mono text-[12px]`}>
            {events.map((e, i) => {
              const day = dayLabel(e.at);
              const showDay = day !== lastDay;
              lastDay = day;
              return (
                <div key={`${e.at}-${i}`} className="flex gap-3 text-[var(--text-secondary)]">
                  <span className="w-20 shrink-0 text-[var(--text-tertiary)]">{showDay ? day : ""}</span>
                  <span className="w-12 shrink-0 tabular-nums">
                    {new Date(e.at).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })}
                  </span>
                  <span className="text-[var(--text-primary)]">{e.event}</span>
                  <span className="truncate">{propsLine(e.props)}</span>
                  {e.surface && <span className="ml-auto shrink-0 text-[var(--text-tertiary)]">{e.surface}</span>}
                </div>
              );
            })}
          </div>
        )}
        {more && (
          <button type="button" className={QUIET_BUTTON} onClick={() => void loadOlder()} disabled={loadingMore}>
            {loadingMore ? "Loading…" : "Load older"}
          </button>
        )}
      </section>

      <section className="space-y-2">
        <h2 className="text-[15px] font-semibold">Survey answers</h2>
        {answers === null ? (
          <Skeleton lines={2} />
        ) : answers.length === 0 ? (
          <p className="text-[var(--text-secondary)]">No survey answers from this person.</p>
        ) : (
          answers.map(({ survey, response }) => (
            <div key={survey.id} className={`${CARD} space-y-2 p-3`}>
              <div className="flex justify-between text-[12px] text-[var(--text-tertiary)]">
                <span>{survey.title}</span>
                <span>{formatTime(response.createdAt)}</span>
              </div>
              <dl className="m-0 grid gap-x-4 gap-y-1 text-[13px] sm:grid-cols-[minmax(0,320px)_1fr]">
                {survey.questions.map((q) => (
                  <React.Fragment key={q.id}>
                    <dt className="text-[var(--text-secondary)]">{q.text}</dt>
                    <dd className="m-0">{answerText(response.answers[q.id])}</dd>
                  </React.Fragment>
                ))}
              </dl>
            </div>
          ))
        )}
      </section>

      <section className="space-y-2">
        <h2 className="text-[15px] font-semibold">Emails</h2>
        {person?.emailsSent?.length ? (
          <p className="text-[13px] text-[var(--text-secondary)]">Sent: {person.emailsSent.map(emailKindLabel).join(", ")}</p>
        ) : null}
        {emails === null ? (
          <Skeleton lines={2} />
        ) : emails.length === 0 ? (
          <p className="text-[var(--text-secondary)]">No gift or recap emails for this person.</p>
        ) : (
          <div className={`${CARD} overflow-x-auto`}>
            <table className="w-full text-left text-[13px]">
              <thead className={TABLE_HEAD}>
                <tr>
                  {["Subject", "Kind", "Status", "Created"].map((h) => (
                    <th key={h} className="px-3 py-2 font-medium">
                      {h}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {emails.map((m) => (
                  <tr key={m.id} className="border-t border-[var(--border-subtle)]">
                    <td className="px-3 py-2">
                      <Link to={`/emails?preview=${encodeURIComponent(m.id)}`} className="hover:underline">
                        {m.subject ?? "(no subject)"}
                      </Link>
                    </td>
                    <td className="px-3 py-2">{emailKindLabel(m.kind)}</td>
                    <td className={`px-3 py-2 ${STATUS_TONE[m.status] ?? ""}`}>{statusLabel(m.status)}</td>
                    <td className="px-3 py-2 tabular-nums">{formatTime(m.createdAt)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
    </div>
  );
}
