import * as React from 'react';
import { MessageResponse } from '../../components/MessageResponse';
import { Box, Text } from '../../ink';

// Row for the `mcp_script` tool (PLAN §3 `metadata.mcpScript`). Live session metadata is on
// `part.state.metadata.mcpScript`; callers pass that object here.
export type McpScriptRunStatus = 'completed' | 'partial' | 'failed' | 'cancelled' | 'effect_unknown';
export interface McpScriptMeta {
  lang?: 'ts';
  script: string;
  servers: string[];
  calls: { server: string; tool: string; ms: number; ok: boolean; error?: string; id?: string; status?: string }[];
  durationMs: number;
  result?: unknown;
  // v1 (handoffs/universal-code-mode-2026-12-01/CONTRACT.md). Missing = legacy meaning of `ok`.
  version?: number;
  executionId?: string;
  status?: string;
  diagnostics?: { code: string; message: string }[];
}

const MAX_SCRIPT_LINES = 15;

// Same words as the app rows (allternit-ai mcp-script-tool.tsx RUN_LABELS).
const RUN_TITLES: Record<string, string> = {
  completed: 'Ran a script', partial: 'Script partially completed', failed: 'Script failed',
  cancelled: 'Script cancelled', effect_unknown: 'Script effect unknown',
};
const RUN_DETAILS: Record<string, string> = {
  partial: 'Some calls did not complete. Review each call before retrying.',
  cancelled: 'The script was cancelled. Check any call that already ran.',
  effect_unknown: 'A call may have taken effect. Confirm its outcome before retrying.',
};

/** A completed run never hides a child that did not succeed; unknown values are never success. */
export function runStatus(m: McpScriptMeta): string | undefined {
  if (m.status === undefined) return undefined;
  if (m.status !== 'completed') return m.status in RUN_TITLES ? m.status : 'unknown';
  if (m.calls.some(c => c.status === 'effect_unknown')) return 'effect_unknown';
  if (m.calls.some(c => c.status !== undefined && c.status !== 'succeeded')) return 'partial';
  return 'completed';
}

export function callSucceeded(c: McpScriptMeta['calls'][number]): boolean {
  return c.status === undefined ? c.ok : c.status === 'succeeded';
}

export function summaryLine(m: McpScriptMeta): string {
  const secs = (m.durationMs / 1000).toFixed(1);
  const n = m.servers.length;
  const c = m.calls.length;
  const status = runStatus(m);
  const title = status === undefined ? 'Ran a script' : RUN_TITLES[status] ?? 'Script status unknown';
  return `${title} · ${n} server${n === 1 ? '' : 's'} · ${c} call${c === 1 ? '' : 's'} · ${secs}s`;
}

export function scriptLines(script: string): string[] {
  const lines = script.split('\n');
  return lines.length > MAX_SCRIPT_LINES
    ? [...lines.slice(0, MAX_SCRIPT_LINES), `… +${lines.length - MAX_SCRIPT_LINES} more lines`]
    : lines;
}

export function renderToolResultMessage(meta: McpScriptMeta | undefined, { verbose }: { verbose: boolean }): React.ReactNode {
  if (!meta) return null;
  if (!verbose) {
    return <MessageResponse height={1}>
        <Text>{summaryLine(meta)}</Text>
      </MessageResponse>;
  }
  const result = meta.result === undefined ? '' : typeof meta.result === 'string' ? meta.result : JSON.stringify(meta.result, null, 2);
  return <MessageResponse>
      <Box flexDirection="column">
        <Text>{summaryLine(meta)}</Text>
        {RUN_DETAILS[runStatus(meta) ?? ''] && <Text color="warning">{RUN_DETAILS[runStatus(meta) ?? '']}</Text>}
        {scriptLines(meta.script).map((l, i) => <Text key={`s${i}`} dimColor>{l}</Text>)}
        {meta.calls.map((c, i) => {
          const ok = callSucceeded(c);
          const state = c.status && c.status !== 'succeeded' && c.status !== 'failed' ? ` · ${c.status.replace('_', ' ')}` : '';
          return <Text key={`c${i}`}>
            <Text color={ok ? 'success' : 'error'}>{ok ? '✓' : '✗'}</Text> {c.server}.{c.tool} <Text dimColor>{c.ms}ms{state}{c.error ? ` · ${c.error}` : ''}</Text>
          </Text>;
        })}
        {(meta.diagnostics ?? []).slice(0, 5).map((d, i) => <Text key={`d${i}`} dimColor>{d.code}: {d.message}</Text>)}
        {result && <Text>{result}</Text>}
      </Box>
    </MessageResponse>;
}
