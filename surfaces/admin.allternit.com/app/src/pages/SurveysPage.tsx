import React, { useCallback, useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { Plus, Trash } from "@phosphor-icons/react";
import { errorText, useApi } from "@/lib/api";
import { formatDate, formatTime } from "@/lib/format";
import {
  THANKS_SURVEY_SEED,
  answerText,
  listOf,
  toResponse,
  toSurvey,
  type QuestionType,
  type Survey,
  type SurveyQuestion,
  type SurveyResponse,
  type SurveyStatus,
} from "@/lib/surveys";
import { CARD, Chip, ErrorLine, INPUT, PRIMARY_BUTTON, PageHeader, QUIET_BUTTON, Skeleton, TABLE_HEAD } from "@/components/ui";

// Our own surveys (CONTRACT.md §10): GET/POST /api/v1/admin/surveys,
// GET /api/v1/admin/surveys/:id/responses. Answers link to the customer record.

const TYPE_LABEL: Record<QuestionType, string> = { multi: "Pick any", scale_1_5: "1–5", text: "Text", yes_no: "Yes / no" };
const STATUS_TONE: Record<SurveyStatus, string> = {
  draft: "text-[var(--text-secondary)]",
  open: "text-[var(--status-success)]",
  closed: "text-[var(--text-tertiary)]",
};

function QuestionsEditor({
  survey,
  onSave,
}: {
  survey: Survey;
  onSave: (questions: SurveyQuestion[], title: string) => Promise<void>;
}) {
  const [title, setTitle] = useState(survey.title);
  const [questions, setQuestions] = useState<SurveyQuestion[]>(survey.questions);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const locked = survey.status !== "draft";

  useEffect(() => {
    setTitle(survey.title);
    setQuestions(survey.questions);
  }, [survey]);

  const patch = (i: number, next: Partial<SurveyQuestion>) =>
    setQuestions((qs) => qs.map((q, j) => (j === i ? { ...q, ...next } : q)));

  const save = async () => {
    setBusy(true);
    setErr(null);
    try {
      await onSave(questions, title.trim() || survey.id);
    } catch (e) {
      setErr(errorText(e, "Unable to save the questions"));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className={`${CARD} space-y-3 p-4`}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="text-[15px] font-semibold">Questions</h2>
        {locked && <span className="text-[12px] text-[var(--text-tertiary)]">Only a draft can be edited. Close it and copy it to change questions.</span>}
      </div>
      <label className="block">
        <span className="text-[12px] text-[var(--text-secondary)]">Title</span>
        <input className={`${INPUT} mt-1 w-full py-1.5`} value={title} disabled={locked} onChange={(e) => setTitle(e.target.value)} />
      </label>
      <ol className="m-0 list-none space-y-3 p-0">
        {questions.map((q, i) => (
          <li key={i} className="space-y-2 rounded-lg border border-[var(--border-subtle)] p-3">
            <div className="flex gap-2">
              <span className="pt-1.5 text-[12px] tabular-nums text-[var(--text-tertiary)]">{i + 1}.</span>
              <input
                aria-label={`Question ${i + 1}`}
                className={`${INPUT} flex-1 py-1.5`}
                value={q.text}
                disabled={locked}
                onChange={(e) => patch(i, { text: e.target.value })}
              />
              <select
                aria-label={`Question ${i + 1} type`}
                className={INPUT}
                value={q.type}
                disabled={locked}
                onChange={(e) => patch(i, { type: e.target.value as QuestionType })}
              >
                {Object.entries(TYPE_LABEL).map(([v, l]) => (
                  <option key={v} value={v}>
                    {l}
                  </option>
                ))}
              </select>
              <label className="flex items-center gap-1 text-[12px] text-[var(--text-secondary)]">
                <input type="checkbox" checked={q.optional === true} disabled={locked} onChange={(e) => patch(i, { optional: e.target.checked })} />
                Optional
              </label>
              <button
                type="button"
                className={QUIET_BUTTON}
                disabled={locked}
                aria-label={`Remove question ${i + 1}`}
                onClick={() => setQuestions((qs) => qs.filter((_, j) => j !== i))}
              >
                <Trash size={14} aria-hidden />
              </button>
            </div>
            {q.type === "multi" && (
              <label className="block pl-6">
                <span className="text-[12px] text-[var(--text-secondary)]">Choices, one per line</span>
                <textarea
                  className={`${INPUT} mt-1 w-full py-1.5`}
                  rows={Math.max(3, q.options?.length ?? 0)}
                  value={(q.options ?? []).join("\n")}
                  disabled={locked}
                  onChange={(e) => patch(i, { options: e.target.value.split("\n") })}
                  onBlur={() => patch(i, { options: (q.options ?? []).map((o) => o.trim()).filter(Boolean) })}
                />
              </label>
            )}
          </li>
        ))}
      </ol>
      <ErrorLine message={err} />
      {!locked && (
        <div className="flex gap-2">
          <button
            type="button"
            className={QUIET_BUTTON}
            onClick={() => setQuestions((qs) => [...qs, { id: `q${qs.length + 1}`, text: "", type: "text", optional: true }])}
          >
            <Plus size={14} aria-hidden /> Add question
          </button>
          <button type="button" className={PRIMARY_BUTTON} disabled={busy} onClick={() => void save()}>
            {busy ? "Saving…" : "Save questions"}
          </button>
        </div>
      )}
    </section>
  );
}

function ResponsesTable({ survey, responses }: { survey: Survey; responses: SurveyResponse[] | null }) {
  if (responses === null) return <Skeleton lines={3} />;
  return (
    <section className="space-y-2">
      <h2 className="text-[15px] font-semibold">Responses · {responses.length}</h2>
      <div className={`${CARD} overflow-x-auto`}>
        <table className="w-full min-w-[900px] text-left text-[13px]">
          <thead className={TABLE_HEAD}>
            <tr>
              <th className="px-3 py-2 font-medium">Customer</th>
              <th className="px-3 py-2 font-medium">Date</th>
              {survey.questions.map((q) => (
                <th key={q.id} className="px-3 py-2 font-medium" title={q.text}>
                  {q.text.length > 28 ? `${q.text.slice(0, 28)}…` : q.text}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {responses.map((r) => (
              <tr key={r.userId} className="border-t border-[var(--border-subtle)] align-top">
                <td className="px-3 py-2">
                  <Link to={`/customers/${encodeURIComponent(r.userId)}`} className="hover:underline">
                    {r.email ?? r.userId}
                  </Link>
                </td>
                <td className="px-3 py-2 tabular-nums">{formatTime(r.createdAt)}</td>
                {survey.questions.map((q) => (
                  <td key={q.id} className="px-3 py-2 text-[var(--text-secondary)]">
                    {answerText(r.answers[q.id])}
                  </td>
                ))}
              </tr>
            ))}
            {responses.length === 0 && (
              <tr>
                <td colSpan={2 + survey.questions.length} className="px-3 py-6 text-center text-[var(--text-secondary)]">
                  No answers yet.
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
    </section>
  );
}

export function SurveysPage() {
  const api = useApi();
  const [surveys, setSurveys] = useState<Survey[] | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [responses, setResponses] = useState<SurveyResponse[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    setError(null);
    try {
      const list = listOf(await api<any>("/api/v1/admin/surveys"), "surveys").map(toSurvey);
      setSurveys(list);
      setSelectedId((cur) => (cur && list.some((s) => s.id === cur) ? cur : list[0]?.id ?? null));
    } catch (e) {
      setSurveys([]);
      setError(errorText(e, "Unable to load surveys"));
    }
  }, [api]);

  useEffect(() => {
    void load();
  }, [load]);

  const selected = surveys?.find((s) => s.id === selectedId) ?? null;

  useEffect(() => {
    if (!selectedId) return;
    let live = true;
    setResponses(null);
    api<any>(`/api/v1/admin/surveys/${encodeURIComponent(selectedId)}/responses`)
      .then((res) => live && setResponses(listOf(res, "responses").map(toResponse)))
      .catch((e) => {
        if (!live) return;
        setResponses([]);
        setError(errorText(e, "Unable to load responses"));
      });
    return () => {
      live = false;
    };
  }, [api, selectedId]);

  const upsert = async (survey: Pick<Survey, "id" | "title" | "questions" | "status">) => {
    await api("/api/v1/admin/surveys", { method: "POST", body: survey });
    await load();
  };

  const createSeed = async () => {
    setBusy(true);
    setError(null);
    try {
      await upsert({ ...THANKS_SURVEY_SEED, status: "draft" });
      setSelectedId(THANKS_SURVEY_SEED.id);
    } catch (e) {
      setError(errorText(e, "Unable to create the survey"));
    } finally {
      setBusy(false);
    }
  };

  const setStatus = async (status: SurveyStatus) => {
    if (!selected) return;
    if (status === "open" && !window.confirm(`Open "${selected.title}"? People with the link can answer from now on.`)) return;
    setBusy(true);
    setError(null);
    try {
      await upsert({ id: selected.id, title: selected.title, questions: selected.questions, status });
    } catch (e) {
      setError(errorText(e, "Unable to change the survey"));
    } finally {
      setBusy(false);
    }
  };

  const hasSeed = surveys?.some((s) => s.id === THANKS_SURVEY_SEED.id);

  return (
    <div className="space-y-5">
      <PageHeader title="Surveys" subtitle="Our own survey pages. Each answer is tied to the customer who gave it." onRefresh={() => void load()}>
        {surveys && !hasSeed && (
          <button type="button" className={PRIMARY_BUTTON} disabled={busy} onClick={() => void createSeed()}>
            <Plus size={14} aria-hidden /> Add {THANKS_SURVEY_SEED.id} draft
          </button>
        )}
      </PageHeader>
      <ErrorLine message={error} />
      {surveys === null ? (
        <Skeleton lines={3} />
      ) : surveys.length === 0 ? (
        <div className={`${CARD} p-6 text-center text-[var(--text-secondary)]`}>No surveys yet.</div>
      ) : (
        <>
          <div className="flex flex-wrap gap-2">
            {surveys.map((s) => (
              <Chip key={s.id} active={s.id === selectedId} onClick={() => setSelectedId(s.id)}>
                {s.title} · <span className={STATUS_TONE[s.status]}>{s.status}</span>
                {s.responseCount != null ? ` · ${s.responseCount}` : ""}
              </Chip>
            ))}
          </div>
          {selected && (
            <>
              <div className="flex flex-wrap items-center gap-3 text-[13px]">
                <code className="text-[var(--text-secondary)]">{selected.id}</code>
                <span className={STATUS_TONE[selected.status]}>{selected.status}</span>
                <span className="text-[var(--text-tertiary)]">created {formatDate(selected.createdAt)}</span>
                <span className="ml-auto flex gap-2">
                  {selected.status !== "open" && (
                    <button type="button" className={PRIMARY_BUTTON} disabled={busy} onClick={() => void setStatus("open")}>
                      Open
                    </button>
                  )}
                  {selected.status === "open" && (
                    <button type="button" className={QUIET_BUTTON} disabled={busy} onClick={() => void setStatus("closed")}>
                      Close
                    </button>
                  )}
                </span>
              </div>
              <QuestionsEditor
                survey={selected}
                onSave={(questions, title) => upsert({ id: selected.id, title, questions, status: selected.status })}
              />
              <ResponsesTable survey={selected} responses={responses} />
            </>
          )}
        </>
      )}
    </div>
  );
}
