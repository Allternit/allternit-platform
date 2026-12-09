import http from 'node:http'
import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { randomUUID, timingSafeEqual } from 'node:crypto'
import { untilToolAbort } from '../utils/toolApprovalLifetime'

/** One Unix endpoint per governed Bash call. No native session/dispatcher identities. */
export async function guidanceTransport(signal: AbortSignal, dispatch: (value: unknown, signal: AbortSignal) => Promise<unknown>) {
  signal.throwIfAborted()
  const directory = await fs.mkdtemp(path.join(os.tmpdir(), 'gzi-'))
  await fs.chmod(directory, 0o700)
  const socket = path.join(directory, 'cap.sock')
  const token = randomUUID()
  const lifetime = new AbortController()
  const abort = AbortSignal.any([signal, lifetime.signal])
  let closed = false
  let queue: Promise<unknown> = Promise.resolve()
  let requests = 0
  const server = http.createServer(async (req, res) => {
    res.setHeader('Content-Type', 'application/json')
    res.setHeader('Cache-Control', 'no-store')
    const expected = Buffer.from(`Bearer ${token}`)
    const supplied = Buffer.from(req.headers.authorization ?? '')
    if (closed || abort.aborted || req.method !== 'POST' || req.url !== '/cap' || supplied.length !== expected.length || !timingSafeEqual(supplied, expected)) {
      res.writeHead(403).end('{"error":"capability_scope_unavailable"}'); return
    }
    if (++requests > 128) { res.writeHead(429).end('{"error":"command_request_limit"}'); return }
    const connection = new AbortController()
    const invocation = AbortSignal.any([abort, connection.signal])
    const disconnected = () => { if (!res.writableFinished) connection.abort(new Error('Capability client disconnected')) }
    res.once('close', disconnected)
    try {
      const chunks: Buffer[] = []
      let size = 0
      for await (const chunk of req) {
        invocation.throwIfAborted()
        size += chunk.length
        if (size > 1024 * 1024) throw new Error('Request too large')
        chunks.push(Buffer.from(chunk))
      }
      const value: unknown = JSON.parse(Buffer.concat(chunks).toString('utf8'))
      const previous = queue
      // Keep serialization tied to the underlying dispatch, even when a waiting
      // client disconnects. An aborted waiter must not let a later job overtake.
      const job = previous.catch(() => undefined).then(() => {
        invocation.throwIfAborted()
        return dispatch(value, invocation)
      })
      queue = job.catch(() => undefined)
      const result = await untilToolAbort(invocation, () => job)
      invocation.throwIfAborted()
      res.end(JSON.stringify(result))
    } catch {
      // Do not serialize host exceptions, paths, raw tool state or MCP metadata.
      if (!res.destroyed) res.writeHead(invocation.aborted ? 409 : 400).end(JSON.stringify({ error: invocation.aborted ? 'capability_cancelled_or_effect_unknown' : 'capability_request_failed' }))
    } finally { res.removeListener('close', disconnected) }
  })
  server.requestTimeout = 30_000
  server.headersTimeout = 10_000
  let disposal: Promise<void> | undefined
  const dispose = () => disposal ??= (async () => {
    closed = true
    lifetime.abort(new Error('Bash capability command scope ended'))
    signal.removeEventListener('abort', onAbort)
    server.closeAllConnections()
    await new Promise<void>(resolve => server.close(() => resolve()))
    await fs.rm(directory, { recursive: true, force: true })
  })()
  const onAbort = () => { void dispose().catch(() => {}) }
  try {
    await fs.writeFile(path.join(directory, 'gizzi-cap'), `#!/bin/sh
# Only command-scoped socket credentials are added to the governed shell.
if [ "$#" -gt 1 ]; then echo '{"error":"usage_json_argument_or_stdin"}'; exit 2; fi
if [ "$#" -eq 1 ]; then
  exec curl -q --silent --fail-with-body --noproxy '*' --proxy '' --unix-socket "$GIZZI_CAP_SOCKET" -H "Authorization: Bearer $GIZZI_CAP_TOKEN" -H 'Content-Type: application/json' --data-binary "$1" http://localhost/cap
fi
exec curl -q --silent --fail-with-body --noproxy '*' --proxy '' --unix-socket "$GIZZI_CAP_SOCKET" -H "Authorization: Bearer $GIZZI_CAP_TOKEN" -H 'Content-Type: application/json' --data-binary @- http://localhost/cap
`, { mode: 0o700 })
    await new Promise<void>((resolve, reject) => {
      server.once('error', reject)
      server.listen(socket, () => { server.off('error', reject); resolve() })
    })
    await fs.chmod(socket, 0o600)
    signal.addEventListener('abort', onAbort, { once: true })
    abort.throwIfAborted()
    return { environment: { GIZZI_CAP_SOCKET: socket, GIZZI_CAP_TOKEN: token, GIZZI_CAP_BIN: directory }, dispose }
  } catch (error) { await dispose(); throw error }
}
