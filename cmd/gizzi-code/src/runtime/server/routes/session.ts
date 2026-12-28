import { saveActivity } from "@/runtime/session/code-activity"
import { subscriptions, switchSubscription } from "@/runtime/session/subscriptions"
import { switchAccount, threadAccounts } from "@/runtime/session/accounts"
import { FabricError } from "@/runtime/providers/fabric/client"
import { Guidance } from "@/runtime/session/guidance"
import { Hono } from "hono"
import { SessionHandoff } from "@/runtime/session/handoff"
import { VendorMessage } from "@/runtime/session/vendor-message"
import { SessionPause } from "@/runtime/session/pause"
import { Budget } from "@/runtime/session/budget"
import { stream } from "hono/streaming"
import { describeRoute, validator, resolver } from "@/runtime/server/openapi"
import z from "zod/v4"
import { Session } from "@/runtime/session"
import { MessageV2 } from "@/runtime/session/message-v2"
import { SessionPrompt } from "@/runtime/session/prompt"
import { RemoteToolHost } from "@/runtime/tools/remote-host"
import { ReviewLoop } from "@/runtime/review/loop"
import { SessionCompaction } from "@/runtime/session/compaction"
import { SessionRevert } from "@/runtime/session/revert"
import { SessionStatus } from "@/runtime/session/status"
import { MembershipGate } from "@/runtime/session/membership-gate"
import { RunRegistry } from "@/runtime/session/run-registry"
import { SessionSummary } from "@/runtime/session/summary"
import { Todo } from "@/runtime/session/todo"
import { BackgroundTask } from "@/runtime/session/background-task"
import { AsyncCalls } from "@/runtime/session/async/calls"
import { SessionTasks } from "@/runtime/session/session-tasks"
import { AgentControl } from "@/runtime/primitives/agent-control"
import { Agent } from "@/runtime/loop/agent"
import { Snapshot } from "@/runtime/session/snapshot"
import { Log } from "@/shared/util/log"
import { PermissionNext } from "@/runtime/tools/guard/permission/next"
import { Bus } from "@/shared/bus"
import { errors } from "@/runtime/server/error"
import { lazy } from "@/shared/util/lazy"
import { SessionTrace } from "@/runtime/session/trace"
import { SessionSupportBundle } from "@/runtime/session/support-bundle"
import { Scratchpad } from "@/runtime/session/scratchpad"
import { Instance } from "@/runtime/context/project/instance"
import { InstanceBootstrap } from "@/runtime/context/project/bootstrap"
import { Identifier } from "@/shared/id/id"
import { runEngine } from "@/cli/factory/engine"
import { $ } from "bun"
import { SessionContextUsage } from "@/runtime/session/context-usage"
import { reviewChanges, reviewScopes } from "@/runtime/session/code-review"
import { LinkedPRs } from "@/runtime/session/linked-prs"

const log = Log.create({ service: "server" })

export const SessionRoutes = lazy(() =>
  new Hono()
    .get("/:sessionID/accounts",
      describeRoute({ summary: "List the thread's accounts", operationId: "session.accounts",
        description: "The signed-in accounts this thread's subscription provider has, each with its own plan usage, and which one the thread runs on.",
        responses: { 200: { description: "Thread accounts", content: { "application/json": { schema: resolver(z.any()) } } }, ...errors(404) } }),
      async c => {
        try {
          return c.json(await threadAccounts(c.req.param("sessionID")))
        } catch (error) {
          // The web subscriptions' computer did not answer: say so, never an empty list.
          if (!(error instanceof FabricError) && (error as Error)?.name !== "TimeoutError") throw error
          return c.json({ error: "accounts_unavailable" }, 503)
        }
      })
    .post("/:sessionID/accounts",
      describeRoute({ summary: "Switch the thread's account", operationId: "session.accounts.switch",
        description: "Runs this thread on another signed-in account from its next message. Starts a new provider conversation with the recent text.",
        responses: { 200: { description: "Switched", content: { "application/json": { schema: resolver(z.object({ switched: z.literal(true) })) } } }, ...errors(400, 404) } }),
      validator("json", z.object({
        account: z.string().regex(/^[A-Za-z0-9_.:-]{1,128}$/),
        revision: z.string().min(1).max(512),
        shareRecentText: z.literal(true),
      }).strict()),
      async c => {
        const { account, revision } = c.req.valid("json")
        try {
          const result = await switchAccount(c.req.param("sessionID"), account, revision)
          if (!("reason" in result)) return c.json({ switched: true })
          if (result.reason === "remote_runtime") return c.json({ error: "remote_runtime" }, 403)
          return c.json({ error: "conflict", reason: result.reason }, 409)
        } catch (error) {
          if (!(error instanceof FabricError) && (error as Error)?.name !== "TimeoutError") throw error
          return c.json({ error: "accounts_unavailable" }, 503)
        }
      })
    .get("/:sessionID/subscriptions", async c => c.json(await subscriptions(c.req.param("sessionID"))))
    .post("/:sessionID/subscriptions",
      validator("json", z.object({
        name: z.string().trim().min(1).max(60),
        revision: z.string().min(1).max(512),
        shareRecentText: z.literal(true),
      }).strict()),
      async c => {
        const { name, revision } = c.req.valid("json")
        const ok = await switchSubscription(c.req.param("sessionID"), name, revision)
        return ok ? c.json({ switched: true }) : c.json({ error: "Account or thread changed. Refresh and try again." }, 409)
      })
    .get("/:sessionID/guidance",
      describeRoute({ summary: "Get Guidance", operationId: "session.guidance.get",
        responses: { 200: { description: "Validated Guidance state", content: { "application/json": { schema: resolver(Guidance.State) } } }, ...errors(404) } }),
      validator("param", z.object({ sessionID: z.string() })),
      async (c) => c.json(await Guidance.get(c.req.valid("param").sessionID)))
    .patch("/:sessionID/guidance",
      describeRoute({ summary: "Set Guidance", operationId: "session.guidance.patch",
        responses: { 200: { description: "Validated Guidance state", content: { "application/json": { schema: resolver(Guidance.State) } } }, ...errors(400, 404), 409: { description: "Stale Guidance revision", content: { "application/json": { schema: resolver(z.object({ error: z.literal("guidance_revision_conflict"), state: Guidance.State })) } } } } }),
      validator("param", z.object({ sessionID: z.string() })), validator("json", Guidance.Patch),
      async (c) => {
        try { return c.json(await Guidance.patch(c.req.valid("param").sessionID, c.req.valid("json"))) }
        catch (error) {
          if (error instanceof Guidance.Conflict) return c.json({ error: "guidance_revision_conflict", state: error.state }, 409)
          throw error
        }
      })
    // Linked PRs (Contract A). The bulk route is registered first so the
    // literal "/prs" wins over "/:sessionID".
    .get(
      "/prs",
      describeRoute({
        summary: "List linked PRs for many sessions",
        description:
          "Return the GitHub pull requests linked to each session. `ids` is a comma-separated list of session IDs; omit it for every session with linked PRs. Stale statuses refresh in the background and arrive as `session.prs.updated` events.",
        operationId: "session.prs.bulk",
        responses: {
          200: {
            description: "Linked PRs by session",
            content: { "application/json": { schema: resolver(z.object({ bySession: z.record(z.string(), LinkedPRs.Info.array()) })) } },
          },
        },
      }),
      validator("query", z.object({ ids: z.string().optional() })),
      async (c) => {
        const { ids } = c.req.valid("query")
        const wanted = (ids ?? "")
          .split(",")
          .map((x) => x.trim())
          .filter(Boolean)
          .slice(0, 500)
        let bySession: Record<string, LinkedPRs.Info[]>
        if (wanted.length === 0) {
          bySession = await LinkedPRs.listAll()
        } else {
          bySession = {}
          await Promise.all(
            wanted.map(async (id) => {
              bySession[id] = await LinkedPRs.list(id)
            }),
          )
        }
        LinkedPRs.refreshStale(bySession)
        return c.json({ bySession })
      },
    )
    .get(
      "/:sessionID/prs",
      describeRoute({
        summary: "List linked PRs",
        description:
          "Return the GitHub pull requests this session created, pushed to, or was linked to by hand. Cached statuses are returned immediately; stale ones refresh in the background.",
        operationId: "session.prs.list",
        responses: {
          200: { description: "Linked PRs", content: { "application/json": { schema: resolver(z.object({ prs: LinkedPRs.Info.array() })) } } },
          ...errors(404),
        },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        await Session.get(sessionID)
        const prs = await LinkedPRs.list(sessionID)
        LinkedPRs.refreshStale({ [sessionID]: prs })
        return c.json({ prs })
      },
    )
    .post(
      "/:sessionID/prs/refresh",
      describeRoute({
        summary: "Refresh linked PRs",
        description: "Force a status refresh of every linked PR on the session from GitHub, then return the list.",
        operationId: "session.prs.refresh",
        responses: {
          200: { description: "Linked PRs", content: { "application/json": { schema: resolver(z.object({ prs: LinkedPRs.Info.array() })) } } },
          ...errors(404),
        },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        await Session.get(sessionID)
        return c.json({ prs: await LinkedPRs.refresh(sessionID) })
      },
    )
    .post(
      "/:sessionID/prs",
      describeRoute({
        summary: "Link a PR",
        description: "Link a GitHub pull request URL to the session by hand.",
        operationId: "session.prs.link",
        responses: {
          200: { description: "Linked PRs", content: { "application/json": { schema: resolver(z.object({ prs: LinkedPRs.Info.array() })) } } },
          ...errors(400, 404),
        },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      validator("json", z.object({ url: z.string() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const { url } = c.req.valid("json")
        await Session.get(sessionID)
        const prs = await LinkedPRs.link(sessionID, url)
        if (!prs) return c.json({ error: "Not a GitHub pull request URL (https://github.com/<owner>/<repo>/pull/<number>)" }, 400)
        return c.json({ prs })
      },
    )
    .delete(
      "/:sessionID/prs",
      describeRoute({
        summary: "Unlink a PR",
        description: "Remove a linked pull request from the session. `url` is the PR URL.",
        operationId: "session.prs.unlink",
        responses: {
          200: { description: "Linked PRs", content: { "application/json": { schema: resolver(z.object({ prs: LinkedPRs.Info.array() })) } } },
          ...errors(400, 404),
        },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      validator("query", z.object({ url: z.string().optional() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const { url } = c.req.valid("query")
        if (!url) return c.json({ error: "url query parameter required" }, 400)
        await Session.get(sessionID)
        return c.json({ prs: await LinkedPRs.unlink(sessionID, url) })
      },
    )
    .get(
      "/:sessionID/scratchpad",
      describeRoute({
        summary: "List session scratchpad files",
        description: "List private and root-session shared scratchpad metadata without returning file contents.",
        operationId: "session.scratchpad.list",
        responses: { 200: { description: "Scratchpad metadata", content: { "application/json": { schema: resolver(z.any()) } } }, ...errors(404) },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        await Session.get(sessionID)
        const result = await Scratchpad.list(sessionID)
        return c.json({
          sessionID: result.scope.sessionID,
          rootSessionID: result.scope.rootSessionID,
          entries: result.entries,
        })
      },
    )
    .get(
      "/:sessionID/scratchpad/file",
      describeRoute({
        summary: "Read a scratchpad file",
        operationId: "session.scratchpad.read",
        responses: { 200: { description: "Scratchpad file", content: { "application/json": { schema: resolver(z.any()) } } }, ...errors(404) },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      validator("query", z.object({ path: z.string().min(1), shared: z.enum(["true", "false"]).optional() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const query = c.req.valid("query")
        await Session.get(sessionID)
        return c.json(await Scratchpad.read({ sessionID, path: query.path, shared: query.shared === "true" }))
      },
    )
    .put(
      "/:sessionID/scratchpad/file",
      describeRoute({
        summary: "Write a scratchpad file",
        operationId: "session.scratchpad.write",
        responses: { 200: { description: "Scratchpad write metadata", content: { "application/json": { schema: resolver(z.any()) } } }, ...errors(400, 404) },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      validator("json", z.object({ path: z.string().min(1), content: z.string(), shared: z.boolean().optional() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const body = c.req.valid("json")
        await Session.get(sessionID)
        return c.json(await Scratchpad.write({ sessionID, ...body }))
      },
    )
    .delete(
      "/:sessionID/scratchpad/file",
      describeRoute({
        summary: "Remove a scratchpad file",
        operationId: "session.scratchpad.remove",
        responses: { 200: { description: "Whether the file was removed", content: { "application/json": { schema: resolver(z.boolean()) } } }, ...errors(400, 404) },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      validator("query", z.object({ path: z.string().min(1), shared: z.enum(["true", "false"]).optional() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const query = c.req.valid("query")
        await Session.get(sessionID)
        return c.json(await Scratchpad.remove({ sessionID, path: query.path, shared: query.shared === "true" }))
      },
    )
    .get(
      "/:sessionID/replay",
      describeRoute({
        summary: "Replay durable session events",
        description: "Return a cursor-bounded append-only trace, optionally with a current-state snapshot for initial hydration.",
        operationId: "session.replay",
        responses: { 200: { description: "Replay page", content: { "application/json": { schema: resolver(z.any()) } } }, ...errors(404) },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      validator("query", z.object({
        after: z.coerce.number().int().min(0).default(0),
        limit: z.coerce.number().int().min(1).max(5000).default(500),
        snapshot: z.enum(["true", "false"]).optional(),
      })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const query = c.req.valid("query")
        const info = await Session.get(sessionID).catch(() => undefined)
        if (!info) return c.json({ error: "Session not found" }, 404)
        const head = SessionTrace.head(sessionID)
        const entries = SessionTrace.list({ sessionID, after: query.after, through: head, limit: query.limit })
        const cursor = entries.at(-1)?.sequence ?? query.after
        const includeSnapshot = query.snapshot === "true" || (query.snapshot === undefined && query.after === 0)
        return c.json({
          sessionID,
          head,
          cursor,
          hasMore: cursor < head,
          snapshot: includeSnapshot ? { info, messages: await Session.messages({ sessionID }) } : undefined,
          entries,
        })
      },
    )
    .get(
      "/:sessionID/support-bundle",
      describeRoute({
        summary: "Export a redacted support bundle",
        description: "Create a local diagnostic ZIP with session state, replay trace, task state, and bounded recent logs.",
        operationId: "session.supportBundle",
        responses: { 200: { description: "Redacted ZIP archive", content: { "application/zip": { schema: resolver(z.any()) } } }, ...errors(404) },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const exists = await Session.get(sessionID).catch(() => undefined)
        if (!exists) return c.json({ error: "Session not found" }, 404)
        const archive = await SessionSupportBundle.create(sessionID)
        c.header("Content-Type", "application/zip")
        c.header("Content-Disposition", `attachment; filename="gizzi-support-${sessionID}.zip"`)
        return c.body(archive as Uint8Array<ArrayBuffer>)
      },
    )
    .get(
      "/:sessionID/background-tasks",
      describeRoute({
        summary: "List session background tasks",
        description: "Return durable background task lifecycle records for a parent session.",
        operationId: "session.backgroundTasks.list",
        responses: { 200: { description: "Background tasks", content: { "application/json": { schema: resolver(z.any()) } } } },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        return c.json(await BackgroundTask.list(sessionID))
      },
    )
    .get(
      "/:sessionID/tasks",
      describeRoute({
        summary: "List session tasks",
        description:
          "Return everything the session delegated: durable background tasks (shells, background subagents) and foreground subagent child sessions. Items with a child session carry its model, summed cost and tokens, and nested child tasks (up to 3 levels).",
        operationId: "session.tasks.list",
        responses: { 200: { description: "Session tasks", content: { "application/json": { schema: resolver(SessionTasks.Item.array()) } } } },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        return c.json(await SessionTasks.list(sessionID))
      },
    )
    .get(
      "/:sessionID/background-tasks/:taskID",
      describeRoute({
        summary: "Get a session background task",
        description: "Return one durable background task record, including its latest output.",
        operationId: "session.backgroundTasks.get",
        responses: { 200: { description: "Background task", content: { "application/json": { schema: resolver(BackgroundTask.Info) } } }, ...errors(404) },
      }),
      validator("param", z.object({ sessionID: z.string(), taskID: z.string() })),
      async (c) => {
        const { sessionID, taskID } = c.req.valid("param")
        const task = await BackgroundTask.get(taskID)
        if (!task || task.parentSessionID !== sessionID) return c.json({ error: "Background task not found" }, 404)
        return c.json(task)
      },
    )
    .post(
      "/:sessionID/background-tasks/:taskID/cancel",
      describeRoute({
        summary: "Cancel a session background task",
        description: "Cancel the owned child session and durably settle its task record.",
        operationId: "session.backgroundTasks.cancel",
        responses: { 200: { description: "Background task cancelled", content: { "application/json": { schema: resolver(z.any()) } } }, ...errors(404) },
      }),
      validator("param", z.object({ sessionID: z.string(), taskID: z.string() })),
      async (c) => {
        const { sessionID, taskID } = c.req.valid("param")
        const task = await BackgroundTask.get(taskID)
        if (!task || task.parentSessionID !== sessionID) return c.json({ error: "Background task not found" }, 404)
        // Cascade like task_stop: the subagent's own agents and shells stop first, deepest first.
        if (task.childSessionID) {
          await AgentControl.stopSubtree(task.childSessionID, {
            reason: "Its parent task was cancelled",
            includeRoot: false,
            archive: false,
          })
          SessionPrompt.cancel(task.childSessionID)
        }
        return c.json(await BackgroundTask.cancel(taskID))
      },
    )
    .get(
      "/:sessionID/tool-calls",
      describeRoute({
        summary: "List session tool calls",
        description:
          "Return the session's async tool calls as tool parts. Pass `status=running` for the calls still running (the Stop list).",
        operationId: "session.toolCalls.list",
        responses: { 200: { description: "Tool call parts", content: { "application/json": { schema: resolver(z.any().array()) } } }, ...errors(404) },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      validator("query", z.object({ status: z.literal("running").optional() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const { status } = c.req.valid("query")
        await Session.get(sessionID)
        return c.json(await AsyncCalls.list(sessionID, status ? { status } : undefined))
      },
    )
    .post(
      "/:sessionID/tool-calls/cancel-all",
      describeRoute({
        summary: "Cancel all running tool calls",
        description: "Stop every running async tool call of the session. Returns the updated tool parts.",
        operationId: "session.toolCalls.cancelAll",
        responses: { 200: { description: "Cancelled tool call parts", content: { "application/json": { schema: resolver(z.any().array()) } } }, ...errors(404) },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const body = z
          .object({ reason: z.string().max(500).optional() })
          .safeParse(await c.req.json().catch(() => ({}))).data
        await Session.get(sessionID)
        return c.json(await AsyncCalls.cancelAll(sessionID, body?.reason))
      },
    )
    .post(
      "/:sessionID/tool-calls/:callID/cancel",
      describeRoute({
        summary: "Cancel a running tool call",
        description:
          "Stop one running async tool call. 200 returns the updated tool part, 404 means the call is unknown, 409 means it is no longer running.",
        operationId: "session.toolCalls.cancel",
        responses: {
          200: { description: "The updated tool part", content: { "application/json": { schema: resolver(z.any()) } } },
          ...errors(404),
          409: { description: "Tool call is no longer running", content: { "application/json": { schema: resolver(z.any()) } } },
        },
      }),
      validator("param", z.object({ sessionID: z.string(), callID: z.string() })),
      async (c) => {
        const { sessionID, callID } = c.req.valid("param")
        const body = z
          .object({ reason: z.string().max(500).optional() })
          .safeParse(await c.req.json().catch(() => ({}))).data
        await Session.get(sessionID)
        const r = await AsyncCalls.cancel(sessionID, callID, body?.reason)
        if (r.ok === true) return c.json(r.part)
        if (r.error === "unknown_call") return c.json({ error: "unknown_call", message: "Tool call not found" }, 404)
        return c.json({ error: "not_running", message: "Tool call is no longer running", part: r.part }, 409)
      },
    )
    .post(
      "/:sessionID/background-tasks/:taskID/interrupt",
      describeRoute({
        summary: "Interrupt a session background task",
        description:
          "Stop a background subagent's current turn and settle its run as interrupted. The child session stays, so it can be resumed; the parent is not told it failed.",
        operationId: "session.backgroundTasks.interrupt",
        responses: {
          200: { description: "The run, settled as interrupted (or as it already was)", content: { "application/json": { schema: resolver(BackgroundTask.Info) } } },
          ...errors(400, 404),
        },
      }),
      validator("param", z.object({ sessionID: z.string(), taskID: z.string() })),
      async (c) => {
        const { sessionID, taskID } = c.req.valid("param")
        // The body is optional (clients mirror cancel, which sends none).
        const body = z
          .object({ reason: z.string().max(500).optional() })
          .safeParse(await c.req.json().catch(() => ({}))).data
        const task = await BackgroundTask.get(taskID)
        if (!task || task.parentSessionID !== sessionID) return c.json({ error: "Background task not found" }, 404)
        if (!task.childSessionID) return c.json({ error: "Only a background subagent can be interrupted" }, 400)
        // The child's newest run is the one to stop (a resumed child has several rows).
        await AgentControl.run({
          sessionID,
          abort: c.req.raw.signal,
          action: "interrupt",
          target: task.childSessionID,
          reason: body?.reason ?? "Interrupted by user",
        })
        const latest = (await BackgroundTask.latestForChild(task.childSessionID)) ?? task
        return c.json(latest)
      },
    )
    .post(
      "/:sessionID/background-tasks/:taskID/resume",
      describeRoute({
        summary: "Resume a session background task",
        description:
          "Start a new background run on the same child session (a new task record) that continues where the interrupted run stopped. Returns the child's running run when it is already running.",
        operationId: "session.backgroundTasks.resume",
        responses: {
          200: { description: "The new (or still running) run", content: { "application/json": { schema: resolver(BackgroundTask.Info) } } },
          ...errors(400, 404),
        },
      }),
      validator("param", z.object({ sessionID: z.string(), taskID: z.string() })),
      async (c) => {
        const { sessionID, taskID } = c.req.valid("param")
        const body = z
          .object({ message: z.string().max(20_000).optional() })
          .safeParse(await c.req.json().catch(() => ({}))).data
        const task = await BackgroundTask.get(taskID)
        if (!task || task.parentSessionID !== sessionID) return c.json({ error: "Background task not found" }, 404)
        if (!task.childSessionID) return c.json({ error: "Only a background subagent can be resumed" }, 400)
        try {
          const result = await AgentControl.run({
            sessionID,
            abort: c.req.raw.signal,
            action: "resume",
            target: task.childSessionID,
            message: body?.message,
          })
          const runID = result.action === "resume" ? result.run_id : undefined
          const run = runID ? await BackgroundTask.get(runID) : await BackgroundTask.latestForChild(task.childSessionID)
          return c.json(run ?? task)
        } catch (error) {
          return c.json({ error: error instanceof Error ? error.message : String(error) }, 400)
        }
      },
    )
    .get(
      "/list",
      describeRoute({
        summary: "List sessions",
        description: "Retrieve a list of all active and archived sessions.",
        operationId: "session.list",
        responses: {
          200: {
            description: "List of sessions",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
        },
      }),
      async (c) => {
        const agentID = c.req.query("agentID")
        const sessions = Array.from(Session.list(agentID ? { agentID } : undefined))
        return c.json(sessions)
      },
    )
    .post(
      "/",
      describeRoute({
        summary: "Create session",
        description: "Create a new session.",
        operationId: "session.create",
        responses: {
          200: {
            description: "Newly created session",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(400),
        },
      }),
      validator("json", z.any()),
      async (c) => {
        const input = c.req.valid("json") as any
        const model = input.model
        if (model && !input.defaultModel) {
          input.defaultModel = model
          input.defaultModelSource = "user"
        }
        // `isolation: "worktree"` (Code's Worktree switch): the session gets its
        // own Agent Tree (gizzi agents tree), seeded from the repo's warm base,
        // and is created inside it. Later requests for the session use its
        // stored directory (server.ts), so every turn runs in the tree.
        if (input?.isolation === "worktree") {
          const tree = await sessionTree(Instance.directory)
          if (tree) {
            const { isolation: _drop, ...rest } = input
            const id = Identifier.descending("session")
            const made = await runEngine<{ tree: { path: string } }>(
              ["--root", tree.root, "agents", "tree", "new", `session/${id.slice(-12)}`, "--owner", `session:${id}`, "--offline"],
              { timeoutMs: 180_000 },
            )
            const session = await Instance.provide({
              directory: made.data.tree.path,
              init: InstanceBootstrap,
              fn: () => Session.create({ ...rest, id }),
            })
            return c.json(session)
          }
        }
        const { isolation: _drop, ...rest } = input ?? {}
        const session = await Session.create(rest)
        return c.json(session)
      },
    )
    .post(
      "/import",
      describeRoute({
        summary: "Import session",
        description:
          "Create a session from a transcript in gizzi's stored shape (messages with their parts). Messages are written in order with new ids, the same way fork copies them. The self-hosted Agents Server uses this to rebuild a session after a restart.",
        operationId: "session.import",
        responses: {
          200: {
            description: "The new session",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(400),
        },
      }),
      validator(
        "json",
        z.object({
          title: z.string().optional(),
          agentID: z.string().optional(),
          messages: z.array(MessageV2.WithParts),
        }),
      ),
      async (c) => {
        const body = c.req.valid("json")
        const session = await Session.importSession(body)
        return c.json(session)
      },
    )
    .get(
      "/status",
      describeRoute({
        summary: "Get all session statuses",
        description: "Retrieve the current status (idle, busy, etc.) for all active sessions.",
        operationId: "session.allStatus",
        responses: {
          200: {
            description: "Session statuses",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
        },
      }),
      async (c) => {
        const status = await SessionStatus.all()
        return c.json(status)
      },
    )
    .get(
      "/:sessionID",
      describeRoute({
        summary: "Get session details",
        description: "Retrieve detailed information about a specific session by its ID.",
        operationId: "session.get",
        responses: {
          200: {
            description: "Session details",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        const session = await Session.get(sessionID)
        return c.json(session)
      },
    )
    .post(
      "/:sessionID/initialize",
      describeRoute({
        summary: "Initialize session",
        description: "Initialize a session with a starting message or context.",
        operationId: "session.initialize",
        responses: {
          200: {
            description: "Session initialized successfully",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(400, 404),
        },
      }),
      validator("param", z.any()),
      validator("json", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        const input = c.req.valid("json") as any
        const session = await Session.initialize({ ...input, sessionID })
        return c.json(session as unknown as null)
      },
    )
    .get(
      "/:sessionID/task-anchor/:messageID",
      describeRoute({
        summary: "Check a task source without returning transcript content",
        operationId: "session.taskAnchor",
        responses: { 200: { description: "Message belongs to this session", content: { "application/json": { schema: resolver(z.object({ present: z.boolean() })) } } } },
      }),
      validator("param", z.object({ sessionID: z.string().min(1).max(200), messageID: z.string().min(1).max(200) })),
      async (c) => {
        const { sessionID, messageID } = c.req.valid("param")
        return c.json({ present: MessageV2.hasTaskAnchor(sessionID, messageID) })
      },
    )
    .get(
      "/:sessionID/messages",
      describeRoute({
        summary: "List session messages",
        description: "Retrieve messages belonging to a specific session, optionally only the newest `limit`.",
        operationId: "session.messages",
        responses: {
          200: {
            description: "List of messages",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      validator("query", z.object({ limit: z.coerce.number().int().min(1).optional() })),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        // `limit` keeps only the newest N messages (list previews need one).
        const { limit } = c.req.valid("query")
        const msgs = await Session.messages({ sessionID, limit })
        return c.json(msgs)
      },
    )
    .get(
      "/:sessionID/branches",
      describeRoute({
        summary: "List earlier turn versions",
        description:
          "Earlier versions of turns that a revert-and-resend (Retry, Edit) replaced, newest first, at most 20. Each branch holds the removed messages (info + parts, tool outputs capped at 8 KB); `anchorMessageId` is the first removed message (the reverted user message).",
        operationId: "session.branches",
        responses: {
          200: {
            description: "Branches, newest first",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        await Session.get(sessionID)
        return c.json(SessionRevert.branches(sessionID))
      },
    )
    /**
     * A live terminal session's model (TerminalLive model switch). POST is a
     * pick in the runtime sheet: it is sent to the terminal now as its own
     * model command; `session.model_switch` reports pending → confirmed when
     * the next reply runs on it (or unsupported / failed). With no terminal
     * attached nothing is sent: the next prompt's model runs on the engine.
     */
    .get(
      "/:sessionID/terminal/model",
      describeRoute({
        summary: "Terminal model state",
        description: "The live terminal's current model, whether it can switch models, and the switch waiting for a reply.",
        operationId: "session.terminalModel",
        responses: {
          200: { description: "Model state", content: { "application/json": { schema: resolver(z.any()) } } },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        await Session.get(sessionID)
        const { TerminalLive } = await import("@/runtime/session/terminal-live")
        return c.json(TerminalLive.modelState(sessionID))
      },
    )
    .post(
      "/:sessionID/terminal/model",
      describeRoute({
        summary: "Switch a terminal's model",
        description:
          "Pick a model for a live terminal session. Returns `switch` (status pending or unsupported; null when the terminal already runs it or no terminal is attached) and the model state.",
        operationId: "session.terminalModelSwitch",
        responses: {
          200: { description: "Switch", content: { "application/json": { schema: resolver(z.any()) } } },
          ...errors(400, 404),
        },
      }),
      validator("param", z.any()),
      validator("json", z.object({ providerID: z.string().min(1), modelID: z.string().min(1) })),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        await Session.get(sessionID)
        const { TerminalLive } = await import("@/runtime/session/terminal-live")
        const sw = TerminalLive.switchModel(sessionID, c.req.valid("json"))
        return c.json({ switch: sw, ...TerminalLive.modelState(sessionID) })
      },
    )
    .post(
      "/:sessionID/message",
      describeRoute({
        summary: "Send message to session",
        description: "Send a prompt message to a session and trigger the agent loop.",
        operationId: "session.prompt",
        responses: {
          200: {
            description: "Message sent successfully",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(400, 404),
        },
      }),
      validator("param", z.any()),
      validator("json", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        const input = c.req.valid("json") as any
        const result = await SessionPrompt.prompt({ ...input, sessionID })
        return c.json(result)
      },
    )
    /**
     * Self-hosted Agents Server preflight (plan decision 8): would a message
     * with these custom tools be refused for a name clash? allternit-agents-
     * server calls this before it stores a user message, because only this
     * child knows the session's MCP tool names. Cheap: no message is stored,
     * no model is called, the session's custom tool set is not changed.
     *
     *   POST /session/{gizzi session id}/custom-tools/check   (also under /v1)
     *   ?directory=<the session's directory>  (the same instance the message
     *   route is called with: MCP servers are per directory)
     *
     * Request body: the body the message route takes (loop.rs message_body)
     * can be sent as is; only these fields are read, the rest is ignored:
     *   { metadata?: { selfhost?: { custom_tools?: CustomTool[] } },
     *     custom_tools?: CustomTool[],   // shortcut; wins over metadata
     *     mcpProxy?: { server, url, sessionId, token } }  // per-user proxy, as on the message route
     *   CustomTool = { type?: "custom", name, description?, input_schema }
     * The session does not have to exist (a first message has no gizzi
     * session yet); the id only selects the session's held per-user proxy.
     *
     * Responses:
     *   200 { ok: true }  no clash (also when GIZZI_TOOL_HOST is not remote
     *                      or there are no custom tools)
     *   409 { error: { type: "conflict_error", code: "custom_tool_conflict",
     *                  message, tool: "<custom tool name>",
     *                  clashes_with: "builtin:<tool>" | "mcp:<server>:<tool>" } }
     *        (the contract's Error schema, selfhost-v1.yaml; `<tool>` of an MCP
     *        clash is the server's own tool name, not mcp__server__tool)
     *   400 { error: { type: "invalid_request_error", code: "invalid_custom_tool",
     *                  message } }  a custom tool the model could not be given
     *        (bad name, schema, duplicate)
     * MCP servers the server adds at turn time (/mcp/add) count only once
     * they have been added to this instance.
     */
    .post(
      "/:sessionID/custom-tools/check",
      describeRoute({
        summary: "Check self-hosted custom tools",
        description:
          "Self-hosted Agents Server preflight: answers 409 custom_tool_conflict when a custom tool has the name of a built-in or MCP tool of the session, without storing anything.",
        operationId: "session.customTools.check",
        responses: {
          200: {
            description: "No clash",
            content: { "application/json": { schema: resolver(z.object({ ok: z.literal(true) })) } },
          },
          400: { description: "invalid_custom_tool", content: { "application/json": { schema: resolver(z.any()) } } },
          409: { description: "custom_tool_conflict", content: { "application/json": { schema: resolver(z.any()) } } },
        },
      }),
      validator("param", z.object({ sessionID: z.string().min(1) })),
      validator("json", z.record(z.string(), z.unknown())),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const body = c.req.valid("json")
        const metadata =
          body.custom_tools !== undefined
            ? { selfhost: { custom_tools: body.custom_tools } }
            : (body.metadata as Record<string, unknown> | undefined)
        try {
          const custom = RemoteToolHost.customToolsFrom(metadata)
          if (custom.length) {
            RemoteToolHost.checkCustomTools(
              custom,
              await SessionPrompt.reservedToolNames({ sessionID, mcpProxy: body.mcpProxy }),
            )
          }
          return c.json({ ok: true as const })
        } catch (error) {
          if (!(error instanceof RemoteToolHost.RemoteToolError)) throw error
          if (error.code === "custom_tool_conflict" && error.conflict) {
            return c.json(
              {
                error: {
                  type: "conflict_error",
                  code: error.code,
                  message: error.message,
                  tool: error.conflict.tool,
                  clashes_with: error.conflict.clashes_with,
                },
              },
              409,
            )
          }
          return c.json({ error: { type: "invalid_request_error", code: error.code, message: error.message } }, 400)
        }
      },
    )
    .post(
      "/:sessionID/command",
      describeRoute({
        summary: "Run command in session",
        description: "Execute a command within a session context.",
        operationId: "session.command",
        responses: {
          200: {
            description: "Command executed",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(400, 404),
        },
      }),
      validator("param", z.any()),
      validator("json", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        const input = c.req.valid("json") as any
        const result = await SessionPrompt.command({ ...input, sessionID })
        return c.json(result)
      },
    )
    .post(
      "/:sessionID/abort",
      describeRoute({
        summary: "Abort session",
        description: "Abort the currently running agent loop for a session.",
        operationId: "session.abort",
        responses: {
          200: {
            description: "Session aborted",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        SessionPrompt.cancel(sessionID)
        // A review → fix loop on this session stops with it.
        ReviewLoop.cancel(sessionID)
        return c.json(true)
      },
    )
    .post(
      "/:sessionID/membership-hold",
      describeRoute({
        summary: "Hold a session for a project attach/detach",
        description:
          "Taken by allternit-api around a project membership change. Refused with 409 while a turn runs; while held, new turns wait. Expires after ttlMs (default 15 s, max 60 s) if never released.",
        operationId: "session.membershipHold",
        responses: {
          200: {
            description: "Hold taken",
            content: { "application/json": { schema: resolver(z.object({ token: z.string(), expiresAt: z.number() })) } },
          },
          409: {
            description: "A turn is running or another hold is live",
            content: { "application/json": { schema: resolver(z.object({ error: z.string() })) } },
          },
        },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const body = (await c.req.json().catch(() => ({}))) as { ttlMs?: unknown }
        const ttl = typeof body?.ttlMs === "number" ? body.ttlMs : MembershipGate.DEFAULT_TTL_MS
        const busy = SessionStatus.get(sessionID).type !== "idle"
        const hold = MembershipGate.hold(sessionID, busy, ttl)
        if (!hold) return c.json({ error: "session has an active turn" }, 409)
        return c.json(hold)
      },
    )
    .delete(
      "/:sessionID/membership-hold/:token",
      describeRoute({
        summary: "Release a project membership hold",
        description: "Releases a hold taken by membership-hold. A stale or unknown token changes nothing.",
        operationId: "session.membershipRelease",
        responses: {
          200: { description: "Whether the hold was released", content: { "application/json": { schema: resolver(z.boolean()) } } },
        },
      }),
      validator("param", z.object({ sessionID: z.string(), token: z.string() })),
      async (c) => {
        const { sessionID, token } = c.req.valid("param")
        return c.json(MembershipGate.release(sessionID, token))
      },
    )
    .delete(
      "/:sessionID",
      describeRoute({
        summary: "Delete session",
        description: "Delete a session and all its messages.",
        operationId: "session.delete",
        responses: {
          200: {
            description: "Session deleted",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        await Session.remove(sessionID)
        return c.json(true)
      },
    )
    .patch(
      "/:sessionID",
      describeRoute({
        summary: "Update session",
        description: "Update session properties like title, archived, permission, surface, mission (the `gizzi mission` label) and glance.",
        operationId: "session.update",
        responses: {
          200: {
            description: "Session updated",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      validator("json", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        const input = c.req.valid("json") as any
        if (input.codeActivity) {
          const session = await Session.get(sessionID)
          await saveActivity(session.id, input.codeActivity)
        }
        if (input.title !== undefined) {
          await Session.setTitle({ sessionID, title: input.title })
        }
        if (input.archived !== undefined) {
          await Session.setArchived({ sessionID, time: input.archived ? Date.now() : undefined })
        }
        if (input.permission !== undefined) {
          await Session.setPermission({ sessionID, permission: input.permission })
        }
        if (input.surface !== undefined) {
          await Session.setSurface({ sessionID, surface: input.surface })
        }
        // `gizzi mission` labels its orchestrator session ("Mission · M2/5").
        if (input.mission !== undefined) {
          await Session.setMission({ sessionID, mission: input.mission === null ? null : Session.Mission.parse(input.mission) })
        }
        if (input.glance !== undefined) {
          const text = typeof input.glance === "string" ? input.glance : input.glance?.text
          await Session.setGlance({ sessionID, glance: text ? { text: String(text), at: Date.now() } : null })
        }
        const session = await Session.get(sessionID)
        return c.json(session)
      },
    )
    .post(
      "/:sessionID/fork",
      describeRoute({
        summary: "Fork session",
        description: "Create a fork of an existing session.",
        operationId: "session.fork",
        responses: {
          200: {
            description: "Forked session",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        const result = await Session.fork({ sessionID })
        return c.json(result)
      },
    )
    .post(
      "/:sessionID/vendor-message",
      describeRoute({
        summary: "Append a vendor reply",
        description:
          "Append an assistant message attributed to a vendor bot (Agent Gateway) without running a turn. Deduped by metadata.remote_event_id.",
        operationId: "session.vendorMessage",
        responses: {
          200: { description: "The stored (or already-stored) message", content: { "application/json": { schema: resolver(z.any()) } } },
          ...errors(400, 404),
        },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      validator("json", z.object({ text: z.string().min(1), metadata: z.record(z.string(), z.any()).optional() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const body = c.req.valid("json")
        return c.json(await VendorMessage.append({ sessionID, text: body.text, metadata: body.metadata }))
      },
    )
    .post(
      "/:sessionID/handoff",
      describeRoute({
        summary: "Hand off session",
        description:
          "End this session's context window with a checkpoint baton and continue in a fresh, linked session. Idempotent: a session that already handed off returns its lineage head.",
        operationId: "session.handoff",
        responses: {
          200: {
            description: "The session that now holds the conversation, and the baton it started from",
            content: { "application/json": { schema: resolver(z.any()) } },
          },
          ...errors(400, 404),
        },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      validator(
        "json",
        z
          .object({
            reason: SessionHandoff.Reason.optional(),
            context: z.string().optional(),
            baton: SessionHandoff.Baton.partial().optional(),
          })
          .optional(),
      ),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const body = c.req.valid("json") ?? {}
        const result = await SessionHandoff.run({
          sessionID,
          reason: body.reason ?? "manual",
          context: body.context,
          baton: body.baton,
        })
        return c.json(result)
      },
    )
    .get(
      "/:sessionID/lineage",
      describeRoute({
        summary: "Session lineage",
        description: "Every context window of this conversation, oldest first; the last one is the head.",
        operationId: "session.lineage",
        responses: {
          200: {
            description: "Sessions in the lineage",
            content: { "application/json": { schema: resolver(z.any()) } },
          },
          ...errors(404),
        },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const sessions = await SessionHandoff.lineage(sessionID)
        return c.json({ head: sessions[sessions.length - 1].id, sessions })
      },
    )
    .get(
      "/:sessionID/context",
      describeRoute({
        summary: "Session context usage",
        description:
          "What fills the session's context window, by category (messages, system prompt, tools, MCP tools, memory files, skills, autocompact buffer, free space), plus the provider's plan usage limits. Estimates until the provider reports a turn's real usage (`basis`).",
        operationId: "session.context",
        responses: {
          200: {
            description: "Context breakdown (null before the first turn) and plan limits",
            content: { "application/json": { schema: resolver(SessionContextUsage.Result) } },
          },
          ...errors(404),
        },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      validator("query", z.object({ limits: z.enum(["true", "false"]).optional() })),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const { limits } = c.req.valid("query")
        return c.json(await SessionContextUsage.read(sessionID, { limits: limits !== "false" }))
      },
    )
    .post(
      "/:sessionID/resume",
      describeRoute({
        summary: "Resume a paused session",
        description:
          "Resume a session paused before a usage limit. Without a model it continues on its own model (normally done automatically at the reset); with one, it is the explicit \"Resume now on …\" on another model. With `cloud: true` it is \"Keep going on Allternit Cloud\": the session switches to the Cloud model in `paused.cloud` for the following turns and continues, or, with no Cloud funds left, returns `{ resumed: false, reason: \"no_funds\" }` without switching. `check: true` only refreshes `paused.cloud`.",
        operationId: "session.resume",
        responses: {
          200: { description: "Resumed", content: { "application/json": { schema: resolver(z.any()) } } },
          ...errors(404),
        },
      }),
      validator("param", z.object({ sessionID: z.string() })),
      validator(
        "json",
        z
          .object({
            model: z.object({ providerID: z.string(), modelID: z.string() }).optional(),
            cloud: z.boolean().optional(),
            check: z.boolean().optional(),
          })
          .optional(),
      ),
      async (c) => {
        const { sessionID } = c.req.valid("param")
        const body = c.req.valid("json") ?? {}
        if (body.cloud) {
          // Decides now (offer, funds); the resumed turn runs in the background.
          const { done: _done, ...result } = await SessionPause.continueOnCloud(sessionID, { check: body.check })
          return c.json(result)
        }
        // The resumed turn runs in the background; the caller follows it on /event.
        void SessionPause.resume(sessionID, { model: body.model }).catch(() => undefined)
        return c.json({ resumed: true })
      },
    )
    .get(
      "/budget/:scope/:targetID",
      describeRoute({
        summary: "Spend against a budget",
        description: "A bot's monthly budget (scope agent) or a thread's budget (scope session): limit, spent, reset.",
        operationId: "session.budget.get",
        responses: { 200: { description: "Budget", content: { "application/json": { schema: resolver(z.any()) } } } },
      }),
      validator("param", z.object({ scope: z.enum(["agent", "session"]), targetID: z.string() })),
      async (c) => {
        const { scope, targetID } = c.req.valid("param")
        const info = await Budget.info(scope, targetID)
        if (info) return c.json(info)
        return c.json({
          scope,
          targetID,
          limitUsd: null,
          spentUsd: scope === "agent" ? Budget.agentSpend(targetID, Budget.monthStart()) : await Budget.lineageSpend(targetID),
        })
      },
    )
    .put(
      "/budget/:scope/:targetID",
      describeRoute({
        summary: "Set a budget",
        description: "Set (or clear with null) a bot's monthly budget or a thread's budget in USD.",
        operationId: "session.budget.set",
        responses: { 200: { description: "Budget", content: { "application/json": { schema: resolver(z.any()) } } } },
      }),
      validator("param", z.object({ scope: z.enum(["agent", "session"]), targetID: z.string() })),
      validator("json", z.object({ limitUsd: z.number().min(0).nullable() })),
      async (c) => {
        const { scope, targetID } = c.req.valid("param")
        const { limitUsd } = c.req.valid("json")
        Budget.set(scope, targetID, limitUsd)
        return c.json((await Budget.info(scope, targetID)) ?? { scope, targetID, limitUsd: null })
      },
    )
    .post(
      "/:sessionID/share",
      describeRoute({
        summary: "Share session",
        description: "Share a session publicly.",
        operationId: "session.share",
        responses: {
          200: {
            description: "Session shared",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        const result = await Session.share(sessionID)
        return c.json(result)
      },
    )
    .get(
      "/:sessionID/diff/:scope",
      validator("param", z.object({ sessionID: z.string(), scope: z.enum(reviewScopes) })),
      async (c) => {
        const { sessionID, scope } = c.req.valid("param")
        return c.json(await reviewChanges(sessionID, scope))
      },
    )
    .get(
      "/:sessionID/diff",
      describeRoute({
        summary: "Get session diff",
        description: "Get file diffs for a session.",
        operationId: "session.diff",
        responses: {
          200: {
            description: "Session diff",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        const result = await Session.diff(sessionID)
        return c.json(result)
      },
    )
    .post(
      "/:sessionID/summarize",
      describeRoute({
        summary: "Summarize session",
        description: "Generate a summary for a session.",
        operationId: "session.summarize",
        responses: {
          200: {
            description: "Session summary",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        // SessionSummary.summarize wants the anchor message id (a USER
        // message — assistant anchors fail the Assistant.summary schema);
        // this route previously passed a bare sessionID and 500'd.
        const messages = await Session.messages({ sessionID })
        const anchor = messages.findLast((m: any) => m.info?.role === "user")
        if (!anchor) return c.json({ error: "Session has no messages to summarize" }, 400)
        const result = await SessionSummary.summarize({ sessionID, messageID: anchor.info.id })
        return c.json((result ?? null) as null)
      },
    )
    .post(
      "/:sessionID/revert",
      describeRoute({
        summary: "Revert session",
        description: "Revert file changes made during a session.",
        operationId: "session.revert",
        responses: {
          200: {
            description: "Session reverted",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      validator("json", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        const input = c.req.valid("json") as any
        const result = await SessionRevert.revert({ sessionID, messageID: input.messageID })
        return c.json(result)
      },
    )
    .post(
      "/:sessionID/unrevert",
      describeRoute({
        summary: "Unrevert session",
        description: "Undo a revert, restoring the session changes.",
        operationId: "session.unrevert",
        responses: {
          200: {
            description: "Session unreverted",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        const result = await SessionRevert.unrevert({ sessionID })
        return c.json(result)
      },
    )
    .get(
      "/:sessionID/children",
      describeRoute({
        summary: "List session children",
        description: "List child sessions (forks) of a session.",
        operationId: "session.children",
        responses: {
          200: {
            description: "Child sessions",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        const result = await Session.children(sessionID)
        return c.json(result)
      },
    )
    .get(
      "/:sessionID/todo",
      describeRoute({
        summary: "Get session todos",
        description: "Get todo items for a session.",
        operationId: "session.todo",
        responses: {
          200: {
            description: "Todo items",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        const result = await Todo.get(sessionID)
        return c.json(result)
      },
    )
    .post(
      "/:sessionID/clear",
      describeRoute({
        summary: "Clear session messages",
        description: "Delete all messages and parts for a session.",
        operationId: "session.clear",
        responses: {
          200: {
            description: "Session cleared",
            content: {
              "application/json": {
                schema: resolver(z.any()),
              },
            },
          },
          ...errors(404),
        },
      }),
      validator("param", z.any()),
      async (c) => {
        const { sessionID } = c.req.valid("param") as any
        await Session.clear(sessionID)
        return c.json(true)
      },
    ),
)


/** The git checkout a new session's tree is cut from, or null outside git. */
async function sessionTree(directory: string): Promise<{ root: string } | null> {
  const top = await $`git rev-parse --show-toplevel`.quiet().nothrow().cwd(directory).text()
  const root = top.trim()
  return root ? { root } : null
}
