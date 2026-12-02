/** Versioned, data-only answers. Layout and executable expressions belong to the app. */
import { z } from 'zod/v4';
import { CATALOG_BY_ID, CATALOG_TEMPLATES, catalogManual, type CatalogEnvelope } from './answer-catalog';

const text = z.string().max(16000);
const label = z.string().min(1).max(240);
const strings = z.array(text).max(100);
const scalar = z.union([text, z.number(), z.boolean(), z.null()]);
const source = z.string().min(1).max(1000);
const id = z.string().regex(/^[a-z][a-z0-9_]{0,39}$/);
const value = z.union([z.number(), z.strictObject({ input: id })]);
// A bounded expression, not JavaScript or a model-written OpenUI program.
type Calculation = number | { input: string } | { op: 'add' | 'subtract' | 'multiply' | 'divide'; left: Calculation; right: Calculation };
const expression: z.ZodType<Calculation> = z.lazy(() => z.union([value, z.strictObject({ op: z.enum(['add', 'subtract', 'multiply', 'divide']), left: expression, right: expression })]));
const format = z.enum(['number', 'currency', 'percent', 'compact']);
const field = z.discriminatedUnion('type', [
  z.strictObject({ id, type: z.literal('number'), label, value: z.number(), min: z.number().optional(), max: z.number().optional(), step: z.number().positive().optional() }),
  z.strictObject({ id, type: z.literal('text'), label, value: text }),
  z.strictObject({ id, type: z.literal('date'), label, value: z.iso.date() }),
  z.strictObject({ id, type: z.literal('select'), label, value: text, options: z.array(label).min(1).max(50) }),
  z.strictObject({ id, type: z.literal('toggle'), label, value: z.boolean() }),
]);
const query = z.strictObject({ tool: z.string().regex(/^[a-zA-Z0-9_.-]+__[a-zA-Z0-9_.-]+$/), args: z.record(z.string(), z.json()), rowsPath: z.string().regex(/^[a-zA-Z0-9_]+(?:\.[a-zA-Z0-9_]+)*$/).optional() });

/*
 * Envelope v1 additive fields (OpenUI channels program, CONTRACT.md in
 * handoffs/openui-channels-2026-12-01). Every field is optional, so cards
 * saved before them still parse. The Rust mirror is allternit-api
 * `answer_contract.rs`; the limits below are the one shared number.
 */
export const ANSWER_APP_HEIGHT = { min: 160, max: 480, default: 280 } as const;
export const MAX_ANSWER_ACTIONS = 4;
export const MAX_PRIMARY_ACTIONS = 1;
export const MAX_ACTION_LABEL_CHARS = 40;
export const MAX_ANSWER_LINE_CHARS = 240;
export const ANSWER_ACTION_ROLES = ['primary', 'later', 'dismiss', 'edit', 'open'] as const;
export const ANSWER_ACTION_KINDS = ['mutation', 'reply', 'inbox'] as const;
export type AnswerActionRole = typeof ANSWER_ACTION_ROLES[number];
export type AnswerActionKind = typeof ANSWER_ACTION_KINDS[number];

const serverRef = z.string().regex(/^[a-zA-Z0-9_][a-zA-Z0-9._:-]{0,127}$/);
const toolRef = z.string().regex(/^[a-zA-Z0-9_][a-zA-Z0-9._\/-]{0,127}$/);
const uiUri = z.string().max(2048).regex(/^ui:\/\/\S+$/) as unknown as z.ZodType<`ui://${string}`>;
const jsonArgs = z.record(z.string(), z.json());

/** An MCP App (`ui://` resource) shown inside the card; it expands into the panel or sheet. Channels show "Open in Allternit" instead. */
export const AnswerAppRegionSchema = z.strictObject({
  serverId: serverRef,
  resourceUri: uiUri,
  title: label,
  toolName: toolRef.optional(),
  toolInput: jsonArgs.optional(),
  /** CSS pixels, 160–480; absent = 280. */
  height: z.number().int().min(ANSWER_APP_HEIGHT.min).max(ANSWER_APP_HEIGHT.max).optional(),
});
export type AnswerAppRegion = z.infer<typeof AnswerAppRegionSchema>;

/**
 * One button at the foot of the card. `mutation` calls `serverId`/`tool` with `args`
 * and always goes through Allow (the inbox approve path, pinned by `contentHash`);
 * `reply` sends the label as the next user turn; `inbox` acts on the card's inbox item.
 */
export const AnswerActionSchema = z.strictObject({
  id,
  label: z.string().min(1).max(MAX_ACTION_LABEL_CHARS),
  role: z.enum(ANSWER_ACTION_ROLES),
  kind: z.enum(ANSWER_ACTION_KINDS),
  serverId: serverRef.optional(),
  tool: toolRef.optional(),
  args: jsonArgs.optional(),
  contentHash: z.string().min(1).max(128).optional(),
});
export type AnswerAction = z.infer<typeof AnswerActionSchema>;

const envelopeExtras = {
  app: AnswerAppRegionSchema.optional(),
  /** One plain sentence at the foot of the card, beside the primary button. */
  answerLine: z.string().min(1).max(MAX_ANSWER_LINE_CHARS).optional(),
  actions: z.array(AnswerActionSchema).max(MAX_ANSWER_ACTIONS).optional(),
};
export interface AnswerEnvelopeExtras { app?: AnswerAppRegion; answerLine?: string; actions?: AnswerAction[] }

const base = { version: z.literal(1), title: label, summary: text.optional(), ...envelopeExtras };
const variant = <T extends string, S extends z.ZodType>(template: T, data: S) => z.strictObject({ ...base, template: z.literal(template), data });

/** No HTML, component names, CSS, actions or expression source is accepted. */
export const BaseAnswerContract = z.discriminatedUnion('template', [
  variant('quick-answer', z.strictObject({ text })),
  variant('comparison', z.strictObject({ columns: z.array(z.strictObject({ title: label, points: strings })).max(8), recommendation: text.optional() })),
  variant('decision', z.strictObject({ question: label, options: z.array(label).min(2).max(9), recommendation: text.optional() })),
  variant('plan', z.strictObject({ items: strings, checked: strings.optional() })),
  variant('how-to', z.strictObject({ steps: strings, verification: text })),
  variant('troubleshooting', z.strictObject({ cause: text, fix: strings, verify: text })),
  variant('status-report', z.strictObject({ done: strings, inProgress: strings, blocked: strings, next: strings })),
  variant('research-brief', z.strictObject({ findings: z.array(z.strictObject({ text, url: z.url().regex(/^https:\/\//i) })).max(50), openQuestions: strings })),
  variant('table', z.strictObject({ headers: z.array(label).min(1).max(30), rows: z.array(z.array(scalar).max(30)).max(200), query: query.optional(), source })),
  variant('chart', z.strictObject({ kind: z.enum(['bar', 'line', 'area', 'pie']), labels: z.array(label).max(100), values: z.array(z.number()).max(100), source })),
  variant('form', z.strictObject({ fields: z.array(field).min(1).max(20), submitLabel: label })),
  variant('calculator', z.strictObject({ inputs: z.array(z.strictObject({ id, label, value: z.number(), min: z.number(), max: z.number(), step: z.number().positive().optional() })).min(1).max(12), results: z.array(z.strictObject({ label, value: expression, format: format.optional(), unit: label.optional(), note: source })).min(1).max(12) })),
]);

/** The catalog templates with the same envelope fields as the core ones (answer-catalog.ts builds only the data). */
const CatalogAnswerContract = z.union(CATALOG_TEMPLATES.map((t) => z.strictObject({ ...base, template: z.literal(t.id), data: t.schema })) as unknown as [z.ZodType, ...z.ZodType[]]) as z.ZodType<CatalogEnvelope & AnswerEnvelopeExtras>;

export const AnswerContract = z.union([BaseAnswerContract, CatalogAnswerContract]);

export type AnswerEnvelope = z.infer<typeof AnswerContract>;
export type AnswerTemplateId = AnswerEnvelope['template'];
export const ANSWER_BODY_FORMAT = 'application/vnd.allternit.answer+json';
export const MAX_ANSWER_BYTES = 65536;

/** Shared by browser and server; the semantic rules below are checked on both. */
// The envelope fields repeat on every template, so the schema keeps one copy of each in $defs.
const contractDefs = z.registry<{ id: string }>();
contractDefs.add(AnswerAppRegionSchema, { id: 'AnswerAppRegion' });
contractDefs.add(AnswerActionSchema, { id: 'AnswerAction' });
export const answerContractJsonSchema = () => z.toJSONSchema(AnswerContract, { metadata: contractDefs });

export function parseAnswerEnvelope(code: string): { answer?: AnswerEnvelope; problems: string[] } {
  if (new TextEncoder().encode(code).length > MAX_ANSWER_BYTES) return { problems: ['Answer exceeds 64 KiB.'] };
  let raw: unknown;
  try { raw = JSON.parse(code); } catch { return { problems: ['Expected a versioned answer template with JSON data.'] }; }
  // Bound recursive query arguments before Zod walks them. Never accept
  // prototype keys in data that will be passed through another evaluator.
  const pending: Array<[unknown, number]> = [[raw, 0]];
  let nodes = 0;
  while (pending.length) {
    const [node, depth] = pending.pop()!;
    if (++nodes > 10000 || depth > 32) return { problems: ['Answer data is too deeply nested or too complex.'] };
    if (node && typeof node === 'object') for (const [key, child] of Object.entries(node)) {
      if (['__proto__', 'prototype', 'constructor'].includes(key)) return { problems: ['Reserved data key.'] };
      pending.push([child, depth + 1]);
    }
  }
  const parsed = AnswerContract.safeParse(raw);
  if (!parsed.success) return { problems: parsed.error.issues.slice(0, 6).map((i) => `${i.path.join('.') || 'answer'}: ${i.message}`) };
  const answer = parsed.data;
  const problems: string[] = answerActionProblems(answer.actions);
  if (answer.template === 'chart' && answer.data.labels.length !== answer.data.values.length) problems.push('Chart labels and values must have the same length.');
  if (answer.template === 'chart' && answer.data.kind === 'pie' && answer.data.values.some((v) => v < 0)) problems.push('Pie values must not be negative.');
  if (answer.template === 'table' && answer.data.rows.some((r) => r.length !== answer.data.headers.length)) problems.push('Every table row must match its headers.');
  if (answer.template === 'plan' && answer.data.checked?.some((s) => !answer.data.items.includes(s))) problems.push('Checked items must belong to the plan.');
  if (answer.template === 'form' || answer.template === 'calculator') {
    const fields = answer.template === 'form' ? answer.data.fields : answer.data.inputs;
    if (new Set(fields.map((f) => f.id)).size !== fields.length) problems.push('Input IDs must be unique.');
    for (const f of fields) {
      if ('min' in f && 'max' in f && f.min !== undefined && f.max !== undefined && f.min > f.max) problems.push(`${f.id}: minimum exceeds maximum.`);
      if (typeof f.value === 'number' && (('min' in f && f.min !== undefined && f.value < f.min) || ('max' in f && f.max !== undefined && f.value > f.max))) problems.push(`${f.id}: value is outside its bounds.`);
      if ('type' in f && f.type === 'select' && !f.options.includes(f.value)) problems.push(`${f.id}: selected value is not an option.`);
    }
    if (answer.template === 'calculator') {
      const ids = new Set(fields.map((f) => f.id));
      for (const result of answer.data.results) {
        const values = [result.value];
        while (values.length) {
          const v = values.pop()!;
          if (typeof v === 'object') {
            if ('op' in v) values.push(v.left, v.right);
            else if (!ids.has(v.input)) problems.push('Calculation refers to an unknown input.');
          }
        }
      }
    }
  }
  return problems.length ? { problems } : { answer, problems: [] };
}

/** Only a checked envelope can reach the compiler. All strings are JSON-escaped. */
export function compileAnswerTemplate(answer: AnswerEnvelope): string {
  const q = JSON.stringify;
  const catalog = CATALOG_BY_ID.get(answer.template);
  if (catalog) {
    const parts = catalog.compile(answer.data);
    if (answer.summary) parts.unshift(`Text(${q(answer.summary)})`);
    if (!parts.length) parts.push('Text("No data yet.")');
    return `root = Answer(${q(answer.title)}, [${parts.join(', ')}])`;
  }
  const lines: string[] = [];
  const children: string[] = [];
  const add = (s: string) => {
    const name = `part${children.length}`;
    lines.push(`${name} = ${s}`);
    children.push(name);
  };
  const section = (title: string, items: string[]) => `Section(${q(title)}, [List(${q(items)})])`;
  if (answer.summary) add(`Text(${q(answer.summary)})`);
  switch (answer.template) {
    case 'quick-answer': add(`Text(${q(answer.data.text)})`); break;
    case 'comparison':
      add(answer.data.columns.length ? `Compare(${q(answer.data.columns)})` : 'Text("No options to compare.")');
      if (answer.data.recommendation) add(`Callout(${q(answer.data.recommendation)})`);
      break;
    case 'decision':
      if (answer.data.recommendation) add(`Text(${q(answer.data.recommendation)})`);
      add(`Choice(${q(answer.data.question)}, ${q(answer.data.options)})`); break;
    case 'plan': lines.push(`$checked = ${q(answer.data.checked ?? [])}`); add(answer.data.items.length ? `Checklist("Plan", ${q(answer.data.items)}, $checked)` : 'Text("No plan items yet.")'); break;
    case 'how-to': add(answer.data.steps.length ? `Steps(${q(answer.data.steps)})` : 'Text("No steps yet.")'); add(`Callout(${q(answer.data.verification)})`); break;
    case 'troubleshooting': add(`Section("Cause", [Text(${q(answer.data.cause)})])`); add(`Steps(${q(answer.data.fix)})`); add(`Section("Verify", [Text(${q(answer.data.verify)})])`); break;
    case 'status-report': for (const [key, title] of [['done', 'Done'], ['inProgress', 'In progress'], ['blocked', 'Blocked'], ['next', 'Next']] as const) add(section(title, answer.data[key].length ? answer.data[key] : ['None reported.'])); break;
    case 'research-brief':
      if (!answer.data.findings.length) add('Text("No findings yet.")');
      for (const finding of answer.data.findings) { add(`Text(${q(finding.text)})`); add(`Link("Source", ${q(finding.url)})`); }
      add(section('Open questions', answer.data.openQuestions.length ? answer.data.openQuestions : ['None reported.'])); break;
    case 'table': {
      let rows = q(answer.data.rows);
      if (answer.data.query) {
        const query = answer.data.query;
        lines.push(`records = Query(${q(query.tool)}, ${q(query.args)}, {"rows":${rows}})`);
        rows = `records.${query.rowsPath ?? 'rows'}`;
      }
      add(`Table(${q(answer.data.headers)}, ${rows})`); add(`Text(${q(answer.data.source)}, "muted")`); break;
    }
    case 'chart': {
      const component = { bar: 'BarChart', line: 'LineChart', area: 'AreaChart', pie: 'PieChart' }[answer.data.kind];
      add(answer.data.values.length ? `${component}(${q(answer.data.labels)}, ${q(answer.data.values)})` : 'Text("No chart data.")');
      add(`Text(${q(answer.data.source)}, "muted")`); break;
    }
    case 'form':
      for (const f of answer.data.fields) {
        lines.push(`$${f.id} = ${q(f.value)}`);
        const value = `$${f.id}`;
        const field = f.type === 'number' ? `NumberField(${q(f.label)}, ${value}, ${f.step ?? 1}, null, null, ${f.min ?? 'null'}, ${f.max ?? 'null'})`
          : f.type === 'select' ? `Select(${q(f.label)}, ${value}, ${q(f.options)})`
          : `${{ text: 'TextField', date: 'DateField', toggle: 'Toggle' }[f.type]}(${q(f.label)}, ${value})`;
        add(field);
      }
      // A form submits the current values, never a model-written action.
      add(`Button(${q(answer.data.submitLabel)}, Action([@ToAssistant(${q(answer.data.submitLabel + ': ')} + ${answer.data.fields.map((f) => `${q(f.label + '=')} + $${f.id}`).join(' + ", " + ' )})]))`);
      break;
    case 'calculator': {
      for (const f of answer.data.inputs) { lines.push(`$${f.id} = ${q(f.value)}`); add(`NumberField(${q(f.label)}, $${f.id}, ${f.step ?? 1}, null, null, ${f.min}, ${f.max})`); add(`Slider(${q("Adjust " + f.label)}, $${f.id}, ${f.min}, ${f.max}, ${f.step ?? 1})`); }
      let calculation = 0;
      const val = (e: Calculation): string => {
        if (typeof e === 'number') return String(e);
        if ('input' in e) return `$${e.input}`;
        const left = val(e.left), right = val(e.right);
        const name = `calculation${calculation++}`;
        const operation = e.op === 'divide' ? `(${right} == 0 ? "Cannot divide by zero" : ${left} / ${right})` : `(${left} ${{ add: '+', subtract: '-', multiply: '*' }[e.op]} ${right})`;
        lines.push(`${name} = (${left} == "Cannot divide by zero" ? "Cannot divide by zero" : (${right} == "Cannot divide by zero" ? "Cannot divide by zero" : ${operation}))`);
        return name;
      };
      for (const r of answer.data.results) {
        add(`Metric(${q(r.label)}, ${val(r.value)}, ${q(r.format ?? 'number')}, ${q(r.unit ?? '')}, ${q(r.note)})`);
      }
      break;
    }
  }
  return [...lines, `root = Answer(${q(answer.title)}, [${children.join(', ')}])`].join('\n');
}

export function canonicalAnswer(code: string): string | null {
  const parsed = parseAnswerEnvelope(code);
  return parsed.answer ? JSON.stringify(parsed.answer) : null;
}

/** Copy only valid user input into a new version; state cannot change the template. */
export function answerWithState(code: string, state: Record<string, unknown>): string | null {
  const answer = parseAnswerEnvelope(code).answer;
  if (!answer) return null;
  if (answer.template === 'plan' && Array.isArray(state.$checked)) {
    answer.data.checked = state.$checked.filter((v): v is string => typeof v === 'string' && answer.data.items.includes(v));
  } else if (answer.template === 'form' || answer.template === 'calculator') {
    const fields = answer.template === 'form' ? answer.data.fields : answer.data.inputs;
    for (const f of fields) {
      const v = state[`$${f.id}`];
      if (v === undefined || typeof v !== typeof f.value) continue;
      if (typeof v === 'number' && !Number.isFinite(v)) continue;
      if (typeof v === 'number' && ('min' in f || 'max' in f)) {
        f.value = Math.min(('max' in f ? f.max : undefined) ?? Infinity, Math.max(('min' in f ? f.min : undefined) ?? -Infinity, v));
      } else if ('type' in f && f.type === 'select') {
        if (typeof v === 'string' && f.options.includes(v)) f.value = v;
      } else if (typeof v === 'string' || typeof v === 'boolean') {
        (f as { value: string | number | boolean }).value = v;
      }
    }
  }
  return canonicalAnswer(JSON.stringify(answer));
}

/** Starts the catalog part of the manual; allternit-api's gateway splits the manual here. */
export const CATALOG_MANUAL_HEADING = '### Catalog templates';

export const ANSWER_TEMPLATE_MANUAL = `## Enforced answer templates
An interactive answer is one data-only JSON object in a fenced code block tagged \`openui\`: exactly {"version":1,"template":"…","title":"…","data":{…}}; summary, app, answerLine and actions optional. No components, CSS, HTML or executable code. Raw OpenUI programs are refused.
Core templates (data):
quick-answer: {text}; comparison: {columns:[{title,points:[string]}],recommendation?}; decision: {question,options:[string],recommendation?}; plan: {items:[string],checked?:[string]}; how-to: {steps:[string],verification}; troubleshooting: {cause,fix:[string],verify}; status-report: {done:[string],inProgress:[string],blocked:[string],next:[string]}; research-brief: {findings:[{text,url:https}],openQuestions:[string]}; table: {headers:[string],rows:[[scalar]],source,query?:{tool:connector__tool,args,rowsPath?}}; chart: {kind:bar|line|area|pie,labels:[string],values:[number],source}; form: {fields:[{id,type:text|date|number|select|toggle,label,value,options?:[string],min?,max?,step?}],submitLabel}; calculator: {inputs:[{id,label,value:number,min,max,step?}],results:[{label,value:number|{input:id}|{op:add|subtract|multiply|divide,left:number|{input:id},right:number|{input:id}},format?:number|currency|percent|compact,unit?,note}]}.
Rules:
- Real data with its source only; empty arrays for no data. No extra keys.
- Chart labels and values are the same length; table rows match headers. Input ids are unique and lowercase. Calculation operands may nest (the envelope depth limit applies).
- A form asks the next assistant turn; it never writes to a connector. Table queries use read-only tools only. Other connector actions go through the approval flow.
- Fact cards (weather, time-zones, conversion, places, link-preview, image-gallery) come only from a tool result in this turn, never memory. If the lookup tool already returned the card, don't write it again. One card per fact. Also state the fact in words, since some apps show text only. Keep every credit, licence and source link. "Here" or "near me": use the shared location only when this turn has one; otherwise ask for a place.
- writing is for a draft the user will send or keep (email, text message, social post, document, note): body is the draft, to and subject when known, at most 2 labelled alternatives, at most 3 writing cards per reply. There is no send action: never say a draft was sent.
- No card when nothing needs picking, adjusting or exploring: decision and option-grid only for a real pick this turn; calculator only when the user will change inputs (state a fixed result in words; use conversion for units and currencies). Otherwise write Markdown.
- Invalid cards fall back to readable text; model-written layouts never run.
Optional on any template (leave out when not needed):
- app: {serverId,resourceUri:"ui://…",title,toolName?,toolInput?,height?:160-480} shows a connected app's own view inside the card. Only a ui:// resource a connector in this chat offers (its tool's _meta.ui.resourceUri), never an invented one.
- answerLine: one plain sentence (max 240 chars) at the foot of the card: what the user can do next.
- actions: at most 4 buttons, at most one primary: [{id,label (max 40 chars),role:primary|later|dismiss|edit|open,kind:mutation|reply|inbox,serverId?,tool?,args?}]. reply sends its label as the user's next message. mutation calls serverId/tool with args only after the user presses Allow; only a mutation has tool or args; never write contentHash. inbox: later snoozes, dismiss dismisses the card's inbox item. role open opens the app. Never say an action ran before the user pressed it.
Example: {"version":1,"template":"decision","title":"Choose a format","data":{"question":"Which format?","options":["PDF","DOCX"]}}

${CATALOG_MANUAL_HEADING} (same envelope and rules; fields are strings unless typed, ? = optional)
${catalogManual()}`;

/** A complete, valid writing envelope; the widgets manual shows it and the tests parse it. */
export const WRITING_EXAMPLE = { version: 1, template: 'writing', title: 'Reply to Sam', data: { variant: 'email', to: 'Sam', subject: 'Friday works', body: 'Hi Sam,\n\nFriday at 2 works for me. See you then.\n\nThanks', alternatives: [{ label: 'Shorter', body: 'Friday at 2 works. See you then!' }] } } as const;

/**
 * The short manual for clients that draw no catalog cards (iOS, the Ink
 * REPL). They send the turn hint `answer_cards: "widgets"` and the runtime
 * adds this instead of the full manual. It covers writing only: lookup fact
 * cards reach those clients as tool results, never as model-written fences.
 * It never contains the "## Enforced answer templates" heading, so the turn
 * guard does not force a template on these clients.
 */
export const ANSWER_WIDGETS_MANUAL = `## Draft blocks
This app draws one kind of card: a writing draft. When the user asks you to write something they will send or keep (an email, text message, social post, document or note), put the draft in a fenced code block tagged \`openui\` containing only a JSON object like:
${JSON.stringify(WRITING_EXAMPLE)}
variant is one of email, text_message, social_post, document, note. to and subject are optional; alternatives is optional, at most 2, each with a label and body. At most 3 drafts per reply. Add one plain sentence outside the block saying what the draft is for. No other templates, components or HTML.
The app offers Copy, Edit, Open in Mail or Messages and Save as doc. It never sends anything, so never say a draft was sent.
Fact cards from the lookup tool appear on their own; still state the fact in words and name its source.`;

/** Semantic action rules the schema cannot state (≤1 primary, unique ids, tools only on mutations). Mirrored by `validate_actions` in answer_contract.rs. */
export function answerActionProblems(actions: readonly AnswerAction[] | undefined): string[] {
  if (!actions?.length) return [];
  const problems: string[] = [];
  if (actions.length > MAX_ANSWER_ACTIONS) problems.push(`At most ${MAX_ANSWER_ACTIONS} actions.`);
  if (actions.filter((a) => a.role === 'primary').length > MAX_PRIMARY_ACTIONS) problems.push('At most one primary action.');
  if (new Set(actions.map((a) => a.id)).size !== actions.length) problems.push('Action IDs must be unique.');
  for (const a of actions) {
    if (a.kind === 'mutation' && (!a.serverId || !a.tool)) problems.push(`${a.id}: a mutation names its serverId and tool.`);
    if (a.kind !== 'mutation' && (a.tool !== undefined || a.args !== undefined)) problems.push(`${a.id}: only a mutation carries a tool or args.`);
  }
  return problems;
}

/** The app region's height in CSS pixels: absent = 280, always within 160–480. */
export function answerAppHeight(app: Pick<AnswerAppRegion, 'height'> | undefined): number {
  const h = app?.height;
  if (typeof h !== 'number' || !Number.isFinite(h)) return ANSWER_APP_HEIGHT.default;
  return Math.min(ANSWER_APP_HEIGHT.max, Math.max(ANSWER_APP_HEIGHT.min, Math.round(h)));
}

/* ------------------------------------------------------------------------------------------
 * Channel cards (Slack, Teams, Discord, Telegram, WhatsApp). One contract for allternit-api
 * (transports, presses, card store) and `gizzi channel-card render` (the Lang compiler).
 * Rust mirror: allternit-api answer_contract.rs. Spec: CONTRACT.md (openui-channels-2026-12-01).
 * ---------------------------------------------------------------------------------------- */

export const CHANNEL_PROVIDERS = ['slack', 'teams', 'discord', 'telegram', 'whatsapp'] as const;
export type ChannelProvider = typeof CHANNEL_PROVIDERS[number];
/** Per provider: `rich` = compiled card, `text` = the plain fallback. Absent provider = rich. */
export type CardPref = 'rich' | 'text';
export const DEFAULT_CARD_PREF: CardPref = 'rich';

/** WhatsApp: Card(text, buttons ≤3, footer?); labels clip at 20 chars; no edits (results go as a follow-up); text only outside the 24-hour window. */
export const WHATSAPP_MAX_BUTTONS = 3;
export const WHATSAPP_BUTTON_LABEL_MAX_CHARS = 20;
export const WHATSAPP_SESSION_WINDOW_HOURS = 24;
/** Telegram `callback_data` limit; the `ca:` id is used on every provider so one parser serves all. */
export const TELEGRAM_CALLBACK_MAX_BYTES = 64;
export const CHANNEL_CALLBACK_PREFIX = 'ca';
export const CARD_ID_PREFIX_CHARS = 8;
/** Reserved action ids for buttons the runtime adds (never valid envelope ids: they contain a dot). */
export const CHANNEL_ACTION_ALLOW = 'ca.allow';
export const CHANNEL_ACTION_CANCEL = 'ca.cancel';
export const CHANNEL_ACTION_SUBMIT = 'ca.submit';
/** Lang variable names the compiler gives buttons, so the engine's actionMap keys are stable: `a<n>` = actions[n]. */
export const CHANNEL_LANG_KEYS = { allow: 'allow', cancel: 'cancel', submit: 'submit', actionPrefix: 'a' } as const;
/** Callback tokens: `0`–`3` = actions[n]; `y` Allow, `x` Cancel, `s` form submit. */
export const CHANNEL_CALLBACK_TOKENS = { allow: 'y', cancel: 'x', submit: 's' } as const;
/** Reserved `$state` keys the runtime sets for the Allow step and results; the compiler reads them. */
export const CHANNEL_STATE_KEYS = { pending: '$ca_pending', stage: '$ca_stage', note: '$ca_note' } as const;
export type ChannelCardStage = 'confirm' | 'running' | 'done' | 'cancelled' | 'failed';
/** Compiler env: set DO_NOT_TRACK=1, and never pass OPENUI_RUNTIME_TELEMETRY_ENABLED through. */
export const CHANNEL_COMPILER_ENV = { DO_NOT_TRACK: '1' } as const;
export const CHANNEL_COMPILER_ENV_REMOVE = ['OPENUI_RUNTIME_TELEMETRY_ENABLED'] as const;

/** First 8 characters of the card id, dashes removed, lowercase. */
export function cardIdPrefix(cardId: string): string {
  return cardId.replace(/-/g, '').toLowerCase().slice(0, CARD_ID_PREFIX_CHARS);
}

/** `ca:<cardId8>:<token>`: Slack action_id, Discord custom_id, Telegram callback_data, Teams data.ca, WhatsApp reply id. */
export function channelCallbackId(cardId: string, token: string): string {
  return `${CHANNEL_CALLBACK_PREFIX}:${cardIdPrefix(cardId)}:${token}`;
}

export function parseChannelCallbackId(raw: string): { cardId8: string; token: string } | null {
  const m = /^ca:([0-9a-z]{1,8}):([0-3ysx])$/.exec(raw);
  return m ? { cardId8: m[1], token: m[2] } : null;
}

/** The callback token for an engine actionMap key (`a2` → `2`, `allow` → `y`), or null for keys that are not buttons. */
export function channelCallbackToken(langKey: string): string | null {
  if (langKey === CHANNEL_LANG_KEYS.allow) return CHANNEL_CALLBACK_TOKENS.allow;
  if (langKey === CHANNEL_LANG_KEYS.cancel) return CHANNEL_CALLBACK_TOKENS.cancel;
  if (langKey === CHANNEL_LANG_KEYS.submit) return CHANNEL_CALLBACK_TOKENS.submit;
  const m = /^a([0-3])$/.exec(langKey);
  return m ? m[1] : null;
}

/** The ChannelAction.actionId a token stands for, given the card's envelope actions. */
export function channelActionIdForToken(token: string, actions: readonly AnswerAction[] | undefined): string | null {
  if (token === CHANNEL_CALLBACK_TOKENS.allow) return CHANNEL_ACTION_ALLOW;
  if (token === CHANNEL_CALLBACK_TOKENS.cancel) return CHANNEL_ACTION_CANCEL;
  if (token === CHANNEL_CALLBACK_TOKENS.submit) return CHANNEL_ACTION_SUBMIT;
  const n = /^[0-3]$/.test(token) ? Number(token) : -1;
  return actions?.[n]?.id ?? null;
}

/** WhatsApp keeps at most 3 buttons: `edit` goes first, then non-primary actions from the end. Order is kept. */
export function whatsappActions<T extends Pick<AnswerAction, 'role'>>(actions: readonly T[]): T[] {
  const kept = [...actions];
  const drop = (pick: (a: T) => boolean) => {
    for (let i = kept.length - 1; i >= 0 && kept.length > WHATSAPP_MAX_BUTTONS; i--) if (pick(kept[i])) kept.splice(i, 1);
  };
  drop((a) => a.role === 'edit');
  drop((a) => a.role !== 'primary');
  return kept.slice(0, WHATSAPP_MAX_BUTTONS);
}

/** Clip a button label to `max` characters (code points), ending with "…" when cut. */
export function clipLabel(label: string, max: number): string {
  const chars = [...label];
  return chars.length <= max ? label : `${chars.slice(0, Math.max(0, max - 1)).join('')}…`;
}

type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };

/** One button press or control change, normalized by allternit-api from any provider's webhook. */
export interface ChannelAction {
  v: 1;
  provider: ChannelProvider;
  bindingId: string;
  conversationId: string;
  messageId: string;
  /** The full channel_cards.card_id the press resolved to. */
  cardId: string;
  /** An envelope action id, or CHANNEL_ACTION_ALLOW / _CANCEL / _SUBMIT. */
  actionId: string;
  /** A control's new value (select, toggle). */
  value?: JsonValue;
  /** A batched form submit (Teams Action.Submit, Slack view_submission, WhatsApp Flow). */
  patch?: Record<string, JsonValue>;
  actor: { platformUserId: string; name?: string };
  /** True when the actor is the binding owner's paired identity (factory_owner_identities). */
  isOwner: boolean;
}

/** The engine's interaction, keyed by Lang actionMap key (not the callback token). */
export interface ChannelCardInteraction { actionId?: string; value?: JsonValue; patch?: Record<string, JsonValue> }

/** stdin of `gizzi channel-card render --provider <p>`. */
export interface ChannelCardRenderInput {
  envelope: AnswerEnvelope;
  /** The stored $state; CHANNEL_STATE_KEYS carry the Allow step. */
  state?: Record<string, JsonValue>;
  interaction?: ChannelCardInteraction;
  /** Web app base URL for the "Open in Allternit" link; the compiler defaults to https://ai.allternit.com. */
  webUrl?: string;
}

/** @openuidev/channels ChartSpec; allternit-api draws the PNG and drops the package's placeholder URL. */
export interface ChannelChartSpec { id: string; type: string; labels: string[]; values: number[]; title?: string; series?: string; xLabel?: string; yLabel?: string }
export interface ChannelFormSpec { title: string; submit: string; fields: Array<{ target: string; kind: string; label: string; initial: unknown; options?: Array<{ value: string; label: string }> }>; action?: unknown }
export type ChannelActionEntry = { kind: 'action'; plan: unknown } | { kind: 'input'; target: string };

/** stdout of `gizzi channel-card render`: the engine's RenderResult plus the Lang source it compiled. */
export interface ChannelCardRenderOutput {
  /** The provider payload (Block Kit blocks, Components V2, Adaptive Card, Telegram message, WhatsApp interactive). */
  output: unknown;
  /** Plain fallback text (notifications, and the `text` card pref). */
  text: string;
  actionMap: Record<string, ChannelActionEntry>;
  charts: ChannelChartSpec[];
  forms: Record<string, ChannelFormSpec>;
  state: Record<string, JsonValue>;
  langSource: string;
}
