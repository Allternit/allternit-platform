/**
 * Driver mode: the first-party "Allternit driver" MCP server.
 *
 * Another agent (agy, Claude Code, Codex) gets the structured computer members
 * (read_ui, act, run_batch, verify, request_human, use_credential, ...) of THIS
 * device. The tool list comes from the toolset schema route and every call goes
 * through the toolset route, so the lease, access tiers, approvals, breaker and
 * audit all apply on the server.
 *
 * There is no approve tool here: a person approves in Allternit (Desktop or
 * phone). The agent then resends the same call with `approval_grant`.
 * The token is never logged.
 *
 * @module driver
 */

import { Server, type CallToolResult, type Tool, type Transport } from '@modelcontextprotocol/server';
import { serveStdio } from '@modelcontextprotocol/server/stdio';

import { toolsetToMcp } from './platform.js';

const THIS_DEVICE = 'this-device';
const API = '/api/v1';

export interface DriverOptions {
  /** Base URL of the local allternit-api (default env ALLTERNIT_API_URL or http://127.0.0.1:8013). */
  apiUrl?: string;
  /** The person's login token (default env ALLTERNIT_TOKEN). */
  token?: string;
  /** Name shown on the agent cursor (optional). */
  agentName?: string;
}

interface ResolvedDriver {
  apiUrl: string;
  token?: string;
  agentName?: string;
}

interface SchemaMember {
  name: string;
  enabled?: boolean;
  reason?: string | null;
  default_enabled?: boolean;
  description?: string;
  input_schema?: Record<string, unknown>;
}

const APPROVAL_GRANT_PROP = {
  type: 'string',
  description:
    'Approval id from an earlier "needs approval" result. After the person approves in Allternit, resend the same call with this set.',
} as const;

function resolve(opts: DriverOptions = {}, env: NodeJS.ProcessEnv = process.env): ResolvedDriver {
  return {
    apiUrl: (opts.apiUrl ?? env.ALLTERNIT_API_URL ?? 'http://127.0.0.1:8013').replace(/\/+$/, ''),
    token: opts.token ?? (env.ALLTERNIT_TOKEN || undefined),
    agentName: opts.agentName,
  };
}

async function api(d: ResolvedDriver, method: string, path: string, body?: unknown): Promise<{ status: number; text: string }> {
  const headers: Record<string, string> = {};
  if (d.token) headers['authorization'] = `Bearer ${d.token}`;
  if (body !== undefined) headers['content-type'] = 'application/json';
  const response = await fetch(`${d.apiUrl}${API}${path}`, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  return { status: response.status, text: await response.text() };
}

/** Tools for tools/list: the schema's members, plus `approval_grant` on each. Never an approve tool. */
export async function listDriverTools(opts: DriverOptions = {}): Promise<Tool[]> {
  const d = resolve(opts);
  const { status, text } = await api(d, 'GET', `/computers/${THIS_DEVICE}/toolset/schema?toolset=computer`);
  if (status < 200 || status >= 300) throw new Error(`Could not read the toolset schema (${status}). Is Allternit running and signed in?`);
  const schema = JSON.parse(text) as { members?: SchemaMember[] };
  const tools: Tool[] = [];
  for (const m of schema.members ?? []) {
    if (/approve/i.test(m.name) || m.default_enabled === false) continue;
    const base = (m.input_schema ?? { type: 'object', properties: {} }) as { properties?: Record<string, unknown> };
    const inputSchema = {
      ...base,
      type: 'object',
      properties: { ...(base.properties ?? {}), approval_grant: APPROVAL_GRANT_PROP },
    };
    const unavailable = m.enabled === false && m.reason ? ` (not available right now: ${m.reason})` : '';
    tools.push({
      name: m.name,
      description: `${m.description ?? m.name}${unavailable}`,
      inputSchema: inputSchema as Tool['inputSchema'],
    });
  }
  return tools;
}

function approvalResult(member: string, body: string): CallToolResult | undefined {
  let parsed: { error?: unknown; approval_id?: string; approval?: { id?: string } };
  try {
    parsed = JSON.parse(body);
  } catch {
    return undefined;
  }
  const code = typeof parsed.error === 'string' ? parsed.error : (parsed.error as { code?: string } | undefined)?.code;
  if (code !== 'approval_required' && code !== 'confirmation_required') return undefined;
  const id = parsed.approval_id ?? parsed.approval?.id;
  const lines = [
    `${member} needs a person's approval before it runs. Ask them to approve it in Allternit (Desktop or phone).`,
    id ? `Approval id: ${id}` : undefined,
    `After they approve, resend the same ${member} call with approval_grant${id ? `="${id}"` : ' set to the approval id'}.`,
  ].filter(Boolean);
  return { isError: true, content: [{ type: 'text', text: lines.join('\n') }] };
}

/** Run one member on this device through the toolset route. */
export async function callDriverTool(
  opts: DriverOptions,
  name: string,
  args: Record<string, unknown>,
): Promise<CallToolResult> {
  if (/approve/i.test(name)) {
    return { isError: true, content: [{ type: 'text', text: `Unknown tool: ${name}` }] };
  }
  const d = resolve(opts);
  const { approval_grant, ...input } = args;
  const body: Record<string, unknown> = { toolset: 'computer', member: name, input };
  if (typeof approval_grant === 'string' && approval_grant) body.approval_grant = approval_grant;
  if (d.agentName) body.agent_name = d.agentName;
  try {
    const { status, text } = await api(d, 'POST', `/computers/${THIS_DEVICE}/toolset`, body);
    if (status === 409) {
      const r = approvalResult(name, text);
      if (r) return r;
    }
    if (status < 200 || status >= 300) return { isError: true, content: [{ type: 'text', text }] };
    return toolsetToMcp((text ? JSON.parse(text) : {}) as Parameters<typeof toolsetToMcp>[0]);
  } catch (error) {
    return { isError: true, content: [{ type: 'text', text: error instanceof Error ? error.message : String(error) }] };
  }
}

export function createDriverServer(opts: DriverOptions = {}): Server {
  const server = new Server({ name: 'allternit-driver', version: '0.1.0' }, { capabilities: { tools: {} } });
  server.setRequestHandler('tools/list', async () => ({ tools: await listDriverTools(opts) }));
  server.setRequestHandler('tools/call', async (request) =>
    callDriverTool(opts, request.params.name, (request.params.arguments as Record<string, unknown>) ?? {}),
  );
  return server;
}

/**
 * Entry point for gizzi (`gizzi driver mcp`): serve the driver MCP over stdio.
 * `transport` is for tests; the default is this process's stdio.
 */
export async function startDriverServer(
  opts: DriverOptions = {},
  transport?: Transport,
): Promise<{ close(): Promise<void> }> {
  const handle = serveStdio(() => createDriverServer(opts), transport ? { transport } : {});
  if (!transport) {
    const shutdown = (): void => process.exit(0);
    process.stdin.on('end', shutdown);
    process.stdin.on('error', shutdown);
  }
  return handle;
}
