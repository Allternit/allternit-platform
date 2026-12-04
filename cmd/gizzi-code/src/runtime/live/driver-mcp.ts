/**
 * `gizzi driver mcp`: the Allternit driver MCP server (stdio) for other agents
 * (agy, Claude Code, Codex). It gives them the structured computer members
 * (read_ui, act, run_batch, verify, request_human, ...) of THIS device.
 *
 * The tool list comes from `GET /api/v1/computers/this-device/toolset/schema`
 * and every call goes through `POST /api/v1/computers/this-device/toolset`, so
 * the lease, access tiers, approvals, breaker and audit all apply on the
 * server. There is no approve tool: a person approves in Allternit, then the
 * agent resends the call with `approval_grant`.
 *
 * Credentials and base URL are the same as the gizzi toolset executor
 * (`fetchWithPlatformToken` + `platformApiBase`). This is the gizzi copy of
 * mcp/computers-server/src/driver.ts: gizzi's build does not compile that
 * package (its exports point at an unbuilt dist/), so the logic lives here and
 * is bundled like team-mcp.ts. stdout is the MCP channel: never print to it.
 */
import { Server, type CallToolResult, type Tool } from "@modelcontextprotocol/server"
import { serveStdio } from "@modelcontextprotocol/server/stdio"
import { fetchWithPlatformToken, platformApiBase, platformSignedIn } from "@/runtime/bots/platform-api"

const DEVICE = "this-device"
const API = "/api/v1"

interface SchemaMember {
  name: string
  enabled?: boolean
  reason?: string | null
  default_enabled?: boolean
  description?: string
  input_schema?: Record<string, unknown>
}

const APPROVAL_GRANT_PROP = {
  type: "string",
  description:
    'Approval id from an earlier "needs approval" result. After the person approves in Allternit, resend the same call with this set.',
} as const

/** ALLTERNIT_API_URL overrides; otherwise the same base the toolset executor uses. */
export function driverApiBase(env: NodeJS.ProcessEnv = process.env): string {
  return (env.ALLTERNIT_API_URL?.trim() || platformApiBase()).replace(/\/+$/, "")
}

async function api(method: string, path: string, body?: unknown): Promise<{ status: number; text: string }> {
  const res = await fetchWithPlatformToken(`${driverApiBase()}${API}${path}`, {
    method,
    headers: body === undefined ? {} : { "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  if (!res) throw new Error("Sign in first: gizzi login")
  return { status: res.status, text: await res.text() }
}

export async function listDriverTools(): Promise<Tool[]> {
  const { status, text } = await api("GET", `/computers/${DEVICE}/toolset/schema?toolset=computer`)
  if (status < 200 || status >= 300) {
    throw new Error(`Could not read the toolset schema (${status}). Is Allternit running and signed in?`)
  }
  const schema = JSON.parse(text) as { members?: SchemaMember[] }
  const tools: Tool[] = []
  for (const m of schema.members ?? []) {
    if (/approve/i.test(m.name) || m.default_enabled === false) continue
    const base = (m.input_schema ?? { type: "object", properties: {} }) as { properties?: Record<string, unknown> }
    const unavailable = m.enabled === false && m.reason ? ` (not available right now: ${m.reason})` : ""
    tools.push({
      name: m.name,
      description: `${m.description ?? m.name}${unavailable}`,
      inputSchema: {
        ...base,
        type: "object",
        properties: { ...(base.properties ?? {}), approval_grant: APPROVAL_GRANT_PROP },
      } as Tool["inputSchema"],
    })
  }
  return tools
}

interface ToolsetContent {
  type: string
  text?: string
  media_type?: string
  data?: string
}
interface ToolsetResult {
  is_error?: boolean
  content?: ToolsetContent[]
  [key: string]: unknown
}

/** Executor result to MCP content: text stays text, images become image content. */
export function toolsetToMcp(result: ToolsetResult): CallToolResult {
  const content: CallToolResult["content"] = []
  for (const item of result.content ?? []) {
    if (item.type === "image" && item.data) {
      content.push({ type: "image", data: item.data, mimeType: item.media_type ?? "image/png" })
    } else if (item.type === "text" && typeof item.text === "string") {
      content.push({ type: "text", text: item.text })
    }
  }
  const { content: _omit, ...rest } = result
  content.push({ type: "text", text: JSON.stringify(rest) })
  return { isError: result.is_error === true, content }
}

function approvalResult(member: string, body: string): CallToolResult | undefined {
  let parsed: { error?: unknown; approval_id?: string; approval?: { id?: string } }
  try {
    parsed = JSON.parse(body)
  } catch {
    return undefined
  }
  const code = typeof parsed.error === "string" ? parsed.error : (parsed.error as { code?: string } | undefined)?.code
  if (code !== "approval_required" && code !== "confirmation_required") return undefined
  const id = parsed.approval_id ?? parsed.approval?.id
  const lines = [
    `${member} needs a person's approval before it runs. Ask them to approve it in Allternit (Desktop or phone).`,
    id ? `Approval id: ${id}` : undefined,
    `After they approve, resend the same ${member} call with approval_grant${id ? `="${id}"` : " set to the approval id"}.`,
  ].filter(Boolean)
  return { isError: true, content: [{ type: "text", text: lines.join("\n") }] }
}

export async function callDriverTool(name: string, args: Record<string, unknown>): Promise<CallToolResult> {
  if (/approve/i.test(name)) return { isError: true, content: [{ type: "text", text: `Unknown tool: ${name}` }] }
  const { approval_grant, ...input } = args
  const body: Record<string, unknown> = { toolset: "computer", member: name, input }
  if (typeof approval_grant === "string" && approval_grant) body.approval_grant = approval_grant
  try {
    const { status, text } = await api("POST", `/computers/${DEVICE}/toolset`, body)
    if (status === 409) {
      const r = approvalResult(name, text)
      if (r) return r
    }
    if (status < 200 || status >= 300) return { isError: true, content: [{ type: "text", text }] }
    return toolsetToMcp((text ? JSON.parse(text) : {}) as ToolsetResult)
  } catch (error) {
    return { isError: true, content: [{ type: "text", text: error instanceof Error ? error.message : String(error) }] }
  }
}

export function createDriverServer(): Server {
  const server = new Server({ name: "allternit-driver", version: "0.1.0" }, { capabilities: { tools: {} } })
  server.setRequestHandler("tools/list", async () => ({ tools: await listDriverTools() }))
  server.setRequestHandler("tools/call", async (request) =>
    callDriverTool(request.params.name, (request.params.arguments as Record<string, unknown>) ?? {}),
  )
  return server
}

/** Serve over stdio. Exits 1 with one stderr line when not signed in. */
export async function serveDriverStdio(): Promise<void> {
  // ALLTERNIT_TOKEN is the driver's documented env token; platform-api reads ALLTERNIT_API_TOKEN.
  if (!process.env.ALLTERNIT_API_TOKEN && process.env.ALLTERNIT_TOKEN) {
    process.env.ALLTERNIT_API_TOKEN = process.env.ALLTERNIT_TOKEN
  }
  if (!(await platformSignedIn())) {
    process.stderr.write("Sign in first: gizzi login\n")
    process.exit(1)
  }
  serveStdio(() => createDriverServer())
  const shutdown = (): void => process.exit(0)
  process.stdin.on("end", shutdown)
  process.stdin.on("error", shutdown)
}
