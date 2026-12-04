// Surveys (CONTRACT.md §10). Response shapes are read tolerantly (camelCase or snake_case)
// because §10 names the routes but not every field.

export type QuestionType = "multi" | "scale_1_5" | "text" | "yes_no";

export interface SurveyQuestion {
  id: string;
  text: string;
  type: QuestionType;
  options?: string[];
  optional?: boolean;
}

export type SurveyStatus = "draft" | "open" | "closed";

export interface Survey {
  id: string;
  title: string;
  questions: SurveyQuestion[];
  status: SurveyStatus;
  createdAt: string | null;
  responseCount: number | null;
}

export interface SurveyResponse {
  userId: string;
  email: string | null;
  answers: Record<string, unknown>;
  createdAt: string | null;
}

type Raw = Record<string, any>;

export function toSurvey(r: Raw): Survey {
  return {
    id: String(r.id),
    title: String(r.title ?? r.id),
    questions: Array.isArray(r.questions) ? r.questions : [],
    status: (r.status ?? "draft") as SurveyStatus,
    createdAt: r.createdAt ?? r.created_at ?? null,
    responseCount: r.responseCount ?? r.response_count ?? r.responses ?? null,
  };
}

export function toResponse(r: Raw): SurveyResponse {
  return {
    userId: String(r.userId ?? r.user_id ?? ""),
    email: r.email ?? null,
    answers: (r.answers ?? {}) as Record<string, unknown>,
    createdAt: r.createdAt ?? r.created_at ?? null,
  };
}

export const listOf = (res: Raw | Raw[], key: string): Raw[] => (Array.isArray(res) ? res : res?.[key] ?? res?.data ?? []);

export function answerText(value: unknown) {
  if (value === null || value === undefined || value === "") return "—";
  if (Array.isArray(value)) return value.join(", ");
  if (typeof value === "boolean") return value ? "yes" : "no";
  return String(value);
}

/** Survey thanks-2026-12 (CONTRACT.md §10), the seed for a new survey. Eoj approves it before the broadcast. */
export const THANKS_SURVEY_SEED: { id: string; title: string; questions: SurveyQuestion[] } = {
  id: "thanks-2026-12",
  title: "How is Allternit going?",
  questions: [
    {
      id: "signed_up_to",
      text: "What did you sign up to do?",
      type: "multi",
      options: [
        "chat with AI models",
        "bots that do work for me",
        "coding with Gizzi",
        "a cloud computer",
        "voice or phone",
        "something else",
      ],
    },
    { id: "how_its_going", text: "How has it gone so far?", type: "scale_1_5" },
    { id: "in_the_way", text: "What got in your way?", type: "text", optional: true },
    { id: "build_next", text: "What should we build next?", type: "text", optional: true },
    { id: "may_email", text: "May we email you about your answers?", type: "yes_no" },
  ],
};
