// Pure mapping from documented Managed Agents session events to gateway event drafts.
// Shapes: shared/managed-agents-events.md (event types), managed-agents-tools.md (evaluated_permission),
// managed-agents-client-patterns.md (tool_confirmation, idle gate). Unknown/noise events (span.*, usage) yield nothing.
// Async tools (handoffs/async-tools-2026-12-10/spec/async-tools-{run,rules,manage,errors}.md): a session created with
// `async_tools: {type:"enabled"}` keeps running while calls wait on Allternit, may list the same call in several idle
// events, and can close a call itself by writing its error result. The helpers below take the session's mode.
import type { GatewayEvent } from "@allternit/agent-gateway";
import type { MaEvent, MaSession, MaThread } from "./client.js";

export interface Draft { type: GatewayEvent["type"]; source: GatewayEvent["source"]; suffix: string; payload: Record<string, unknown> }

/** How the session runs tool calls. Fixed at session create; read from the session for sessions we did not create. */
export type ToolsMode = "sync" | "async";

/** C4 text used when Allternit ends a custom call early and does not know how it ended. */
export const STOPPED_UNKNOWN_TEXT = "This tool call was stopped before it finished. Its outcome is unknown.";

const textOf = (content: unknown): string =>
  Array.isArray(content) ? content.map((b) => (b && (b as { type?: string }).type === "text" ? String((b as { text?: unknown }).text ?? "") : "")).join("") : "";

/**
 * The session's async tools mode. Absent, `null` or `{type:"disabled"}` is sync. `enabled` is async. A type this code
 * does not recognise is treated as async: the async handling (answer each call's own event, ignore repeated idle
 * listings, keep following the session past requires_action) is also correct for a sync session, the reverse is not.
 */
export function asyncToolsMode(s: Pick<MaSession, "async_tools"> | undefined): ToolsMode {
  const t = s?.async_tools && typeof s.async_tools === "object" ? s.async_tools.type : undefined;
  if (t === undefined || t === null || t === "disabled") return "sync";
  return "async";
}

export const isToolUse = (e: MaEvent) => e.type === "agent.tool_use" || e.type === "agent.mcp_tool_use";
/** A call that needs a person's confirmation: built-in, MCP and custom tool calls whose evaluated_permission is ask. */
export const needsApproval = (e: MaEvent) => (isToolUse(e) || e.type === "agent.custom_tool_use") && e.evaluated_permission === "ask";
/** A call that waits on Allternit: every custom tool call, and every call that needs confirmation. */
export const waitsOnUs = (e: MaEvent) => e.type === "agent.custom_tool_use" || needsApproval(e);

/** The call id a result event answers, "" if the event is not a tool result. */
export const resultCallId = (e: MaEvent): string => {
  switch (e.type) {
    case "user.custom_tool_result": return String(e.custom_tool_use_id ?? "");
    case "agent.tool_result": return String(e.tool_use_id ?? "");
    case "agent.mcp_tool_result": return String(e.mcp_tool_use_id ?? "");
    default: return "";
  }
};

/** stop reason of an idle event, "" if none */
export const stopType = (e: MaEvent): string => String((e.stop_reason as { type?: string } | undefined)?.type ?? "");
/**
 * The documented "turn is truly over" gate: terminated, or idle for any reason other than requires_action
 * (end_turn, budget_reached, retries_exhausted, or a reason this code does not know). Same in both modes: with async
 * tools, end_turn means no script is open; after other stops scripts can stay open (see `scriptsMayBeOpen`).
 */
export const isTurnEnd = (e: MaEvent) => e.type === "session.status_terminated" || (e.type === "session.status_idle" && stopType(e) !== "requires_action");

/**
 * idle(requires_action) that should hand control back to whoever follows the turn.
 * - sync: always (nothing runs until every listed call is answered).
 * - async: only if it lists a call that still waits on us. Several idle events can list the same call; one that only
 *   lists calls we already answered (or the server closed) is a repeat to ignore (async-tools-run.md, "Check the
 *   result"), and the call's own event, not the idle, is what we act on.
 */
export const isPaused = (e: MaEvent, mode: ToolsMode = "sync", stillWaiting: (callId: string) => boolean = () => true) =>
  e.type === "session.status_idle" && stopType(e) === "requires_action" && (mode === "sync" || waitingOn(e).some(stillWaiting));

/** After a stop other than end_turn, an async session's scripts can stay open and keep the session running. */
export const scriptsMayBeOpen = (e: MaEvent, mode: ToolsMode) =>
  mode === "async" && e.type === "session.status_idle" && !["end_turn", "requires_action", ""].includes(stopType(e));

/** Event ids an idle(requires_action) is waiting on (tool confirmations and custom tool results). */
export const waitingOn = (e: MaEvent): string[] => {
  const ids = (e.stop_reason as { event_ids?: unknown } | undefined)?.event_ids;
  return Array.isArray(ids) ? ids.map(String) : [];
};

/**
 * Who wrote a custom tool result: us (our send was in flight or done), the server or a script (the call was open here
 * and we never sent one), or unknown (read from history, e.g. after adoption, where nothing shows the author).
 */
export type ResultAuthor = "allternit" | "server" | "unknown";

/**
 * `live`: the event arrived on the session's SSE stream as it happened. Managed Agents streams whole `agent.message`
 * events (no token-level deltas), so each one becomes one delta + completed pair; `buffered: true` marks a message that
 * was only recovered from history (backfill after a disconnect, adoption, or a read while no stream was open).
 * `resultAuthor`: for `user.custom_tool_result`, whether Allternit sent it. The server writes this event too when it
 * closes a call, and a script can send it, so a result we did not send is the vendor's, never proof of approval.
 */
export function normalize(e: MaEvent, opts: { live?: boolean; mode?: ToolsMode; resultAuthor?: ResultAuthor } = {}): Draft[] {
  const mode = opts.mode ?? "sync";
  switch (e.type) {
    case "user.message":
      return [{ type: "agent.activity.started", source: "allternit", suffix: "user", payload: { state: "message_sent", text: textOf(e.content), queued: e.processed_at == null } }];
    case "agent.message": {
      const text = textOf(e.content);
      return [
        { type: "agent.message.delta", source: "vendor", suffix: "delta", payload: { text, buffered: !opts.live, granularity: "event" } },
        { type: "agent.message.completed", source: "vendor", suffix: "completed", payload: { text } },
      ];
    }
    case "agent.thinking": return [{ type: "agent.activity.started", source: "vendor", suffix: "thinking", payload: { state: "thinking" } }];
    case "agent.tool_use":
    case "agent.mcp_tool_use":
    case "agent.custom_tool_use": {
      const custom = e.type === "agent.custom_tool_use";
      const call: Draft = { type: "agent.tool.called", source: "vendor", suffix: "call", payload: custom
        // The call waits until Allternit answers with user.custom_tool_result (sync: the session idles at requires_action).
        ? { phase: "use", custom: true, toolUseId: e.id, name: e.name, input: e.input, sessionThreadId: e.session_thread_id ?? null, awaiting: "allternit",
            evaluatedPermission: e.evaluated_permission, async: mode === "async" }
        : { phase: "use", toolUseId: e.id, name: e.name, mcp: e.type === "agent.mcp_tool_use", mcpServer: e.mcp_server_name, input: e.input,
            evaluatedPermission: e.evaluated_permission, evaluation: e.evaluation, sessionThreadId: e.session_thread_id ?? null, async: mode === "async" } };
      if (!needsApproval(e)) return [call];
      return [call, { type: "agent.approval.requested", source: "vendor", suffix: "approval", payload: {
        approvalId: e.id, authority: "vendor", action: `${String(e.name)} ${JSON.stringify(e.input ?? {})}`.slice(0, 500), toolName: e.name, evaluation: e.evaluation,
        custom: custom || undefined,
        // async-tools-safety.md: an approval holds back this one call; the agent's other work, files and shell go on.
        ...(mode === "async" ? { holdsOneCall: true } : {}) } }];
    }
    case "agent.tool_result":
    case "agent.mcp_tool_result":
      return [{ type: "agent.tool.called", source: "vendor", suffix: "result", payload: { phase: "result", toolUseId: resultCallId(e), isError: Boolean(e.is_error) } }];
    case "user.custom_tool_result": {
      const by = opts.resultAuthor ?? "allternit";
      return [{ type: "agent.tool.called", source: by === "allternit" ? "allternit" : "vendor", suffix: "result", payload: {
        phase: "result", custom: true, toolUseId: e.custom_tool_use_id, isError: Boolean(e.is_error), text: textOf(e.content),
        writtenBy: by, ...(by === "server" ? { closedByServer: Boolean(e.is_error) } : {}) } }];
    }
    case "user.tool_confirmation":
      return [{ type: "agent.approval.resolved", source: "allternit", suffix: "resolved", payload: {
        approvalId: e.tool_use_id, outcome: e.result === "allow" ? "approved" : "denied", authority: "vendor" } }];
    case "session.status_running": return [{ type: "agent.task.updated", source: "vendor", suffix: "status", payload: { kind: "session_status", status: "running" } }];
    case "session.status_idle": return [{ type: "agent.task.updated", source: "vendor", suffix: "status", payload: {
      kind: "session_status", status: "idle", stopReason: stopType(e) || null, final: isTurnEnd(e),
      // async-tools-rules.md "How a thread goes idle after a stop": read stop_details too (a refusal can come as end_turn).
      ...(e.stop_details !== undefined ? { stopDetails: e.stop_details } : {}),
      ...(scriptsMayBeOpen(e, mode) ? { scriptsMayBeOpen: true } : {}) } }];
    case "session.thread_status_idle": return [{ type: "agent.task.updated", source: "vendor", suffix: "thread_status", payload: {
      kind: "thread_status", status: "idle", sessionThreadId: e.session_thread_id ?? null, stopReason: stopType(e) || null } }];
    case "session.status_terminated": return [{ type: "agent.task.updated", source: "vendor", suffix: "status", payload: { kind: "session_status", status: "terminated", final: true } }];
    case "session.status_rescheduled": return [{ type: "agent.task.updated", source: "vendor", suffix: "status", payload: { kind: "session_status", status: "rescheduling" } }];
    case "session.error": {
      const err = (e.error ?? {}) as { type?: string; message?: string; retry_status?: { type?: string } };
      return [{ type: "agent.health.changed", source: "vendor", suffix: "error", payload: {
        status: "degraded", errorType: err.type ?? "session_error", retryStatus: err.retry_status?.type ?? null,
        ...(err.message ? { message: String(err.message).slice(0, 500) } : {}),
        // async-tools-errors.md: the session staying running after an error is expected while scripts are open;
        // interrupt to end them.
        ...(mode === "async" ? { scriptsMayBeOpen: true } : {}) } }];
    }
    default: return [];
  }
}

/** One call that waits on Allternit, as reconnect finds it. */
export interface OpenCall { toolUseId: string; type: string; name: string; input: unknown; custom: boolean; needsConfirmation: boolean; sessionThreadId: string | null }

/**
 * Reconnect steps 2-5 (async-tools-manage.md "Reconnect to a session"), pure. `byThread` holds every listed thread's
 * events read from the start (the primary thread's list also carries its subagents' calls). Returns the calls that
 * still wait on Allternit; step 6 (skip calls the caller already started) is the caller's durable record.
 */
export function openCallsFromThreads(primaryThreadId: string, threads: MaThread[], byThread: Map<string, MaEvent[]>): OpenCall[] {
  const calls = new Map<string, OpenCall>();
  const results = new Set<string>();
  const confirmed = new Set<string>();
  const latestIdle = new Map<string, MaEvent>();
  for (const [tid, evs] of byThread) {
    for (const e of evs) {
      if (waitsOnUs(e) && !calls.has(e.id)) {
        calls.set(e.id, { toolUseId: e.id, type: e.type, name: String(e.name ?? ""), input: e.input, custom: e.type === "agent.custom_tool_use",
          needsConfirmation: needsApproval(e), sessionThreadId: (e.session_thread_id as string | undefined) ?? (tid === primaryThreadId ? null : tid) });
      }
      // A result on the thread that made the call, or the error copy the primary thread gets, settles the call.
      const rid = resultCallId(e); if (rid) results.add(rid);
      if (e.type === "user.tool_confirmation") confirmed.add(String(e.tool_use_id));
      if (e.type === "session.thread_status_idle" && e.session_thread_id) latestIdle.set(String(e.session_thread_id), e);
      else if (e.type === "session.status_idle" && tid === primaryThreadId) latestIdle.set(primaryThreadId, e);
    }
  }
  const status = new Map(threads.map((t) => [t.id, t.status ?? ""]));
  return [...calls.values()].filter((c) => {
    if (results.has(c.toolUseId)) return false; // step 3
    if (!c.custom && confirmed.has(c.toolUseId)) return false; // step 3: built-in / MCP call already confirmed
    const tid = c.sessionThreadId ?? primaryThreadId;
    if (status.get(tid) === "terminated") return false; // step 4
    const idle = latestIdle.get(tid);
    if (status.get(tid) === "idle" && idle && stopType(idle) === "retries_exhausted") return false; // step 5
    return true;
  });
}
