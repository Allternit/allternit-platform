/**
 * Driver mode against a fake allternit-api on a real HTTP socket:
 * the tool list is the v2 members with no approve tool, calls go to the
 * this-device toolset route, and a 409 tells the person to approve in Allternit.
 */

import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { describe, it, expect, beforeAll, afterAll } from 'vitest';

import { callDriverTool, listDriverTools } from '../src/driver.js';

const member = (name: string, extra: Record<string, unknown> = {}) => ({
  name,
  enabled: true,
  default_enabled: true,
  description: `${name} member`,
  input_schema: { type: 'object', properties: { target: { type: 'string' } } },
  ...extra,
});

let server: Server;
let apiUrl = '';
const seen: Array<{ method: string; url: string; auth?: string; body: string }> = [];

beforeAll(async () => {
  server = createServer((req, res) => {
    let body = '';
    req.on('data', (c) => (body += c));
    req.on('end', () => {
      seen.push({ method: req.method ?? '', url: req.url ?? '', auth: req.headers.authorization, body });
      res.setHeader('content-type', 'application/json');
      if (req.method === 'GET' && req.url?.startsWith('/api/v1/computers/this-device/toolset/schema')) {
        res.end(
          JSON.stringify({
            members: [
              member('screenshot'),
              member('read_ui'),
              member('act'),
              member('run_batch'),
              member('verify'),
              member('request_human'),
              member('use_credential'),
              member('javascript_exec', { default_enabled: false, enabled: false }),
            ],
          }),
        );
      } else if (req.method === 'POST' && req.url === '/api/v1/computers/this-device/toolset') {
        const parsed = JSON.parse(body) as { member: string; approval_grant?: string };
        if (parsed.member === 'act' && !parsed.approval_grant) {
          res.statusCode = 409;
          res.end(JSON.stringify({ error: 'approval_required', approval_id: 'apr_7', is_error: true }));
        } else {
          res.end(JSON.stringify({ is_error: false, content: [{ type: 'text', text: `ran ${parsed.member}` }] }));
        }
      } else {
        res.statusCode = 404;
        res.end('{}');
      }
    });
  });
  await new Promise<void>((r) => server.listen(0, '127.0.0.1', r));
  apiUrl = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
});

afterAll(() => new Promise<void>((r) => server.close(() => r())));

describe('driver mode', () => {
  it('lists the structured members and no approve tool', async () => {
    const tools = await listDriverTools({ apiUrl, token: 'tok' });
    const names = tools.map((t) => t.name);
    for (const n of ['read_ui', 'act', 'run_batch', 'verify', 'request_human']) expect(names).toContain(n);
    expect(names.some((n) => n.includes('approve'))).toBe(false);
    expect(names).not.toContain('javascript_exec');
    const act = tools.find((t) => t.name === 'act');
    expect(Object.keys((act?.inputSchema as { properties: object }).properties)).toContain('approval_grant');
    expect(seen[0]?.auth).toBe('Bearer tok');
  });

  it('tells the agent to get approval in Allternit on a 409, then runs with the grant', async () => {
    const first = await callDriverTool({ apiUrl, token: 'tok' }, 'act', { target: 'Send' });
    expect(first.isError).toBe(true);
    const text = (first.content[0] as { text: string }).text;
    expect(text).toContain('approve it in Allternit');
    expect(text).toContain('apr_7');
    expect(text).toContain('approval_grant');

    const second = await callDriverTool({ apiUrl, token: 'tok' }, 'act', { target: 'Send', approval_grant: 'apr_7' });
    expect(second.isError).toBe(false);
    const post = seen.filter((c) => c.method === 'POST').at(-1);
    expect(JSON.parse(post?.body ?? '{}')).toEqual({
      toolset: 'computer',
      member: 'act',
      input: { target: 'Send' },
      approval_grant: 'apr_7',
    });
  });

  it('has no way to call an approve tool', async () => {
    const r = await callDriverTool({ apiUrl, token: 'tok' }, 'computer_approve', {});
    expect(r.isError).toBe(true);
  });
});
