/**
 * Workspace Routes — /v1/workspace
 *
 * Clean resource-oriented API for agent workspace operations.
 * Backed by the filesystem (.gizzi/ directory) — same contract
 * a cloud backend would implement later.
 *
 * Resources:
 *   GET    /v1/workspace              — detect active workspace + summary
 *   POST   /v1/workspace/init         — create workspace (flat or 5-layer)
 *   POST   /v1/workspace/import       — import from ~/.openclaw/workspace/
 *   GET    /v1/workspace/identity     — full identity (all markdown files)
 *   PUT    /v1/workspace/identity     — write a single identity file
 *   GET    /v1/workspace/layers       — layer availability status
 *   GET    /v1/workspace/memory       — read memory entries
 *   POST   /v1/workspace/memory       — append a memory entry
 *   GET    /v1/workspace/skills       — list skills in workspace
 */

import path from "path"
import fs from "fs/promises"
import { randomUUID } from "crypto"
import { Hono } from "hono"
import { describeRoute, resolver, validator } from "@/runtime/server/openapi"
import z from "zod/v4"
import { Instance } from "@/runtime/context/project/instance"
import { Global } from "@/runtime/context/global"
import * as Bridge from "@/runtime/kernel/bridge"
import { Workspace } from "@/runtime/workspace/workspace"
import { AgentWorkspace } from "@/runtime/memory/memory"
import { Skill } from "@/runtime/skills/skill"
import { clearWorkspaceCache } from "@/runtime/session/session-context"
import { Filesystem } from "@/shared/util/filesystem"
import { Log } from "@/shared/util/log"
import { WorkspaceRegistry } from "@/runtime/workspace/registry"

const log = Log.create({ service: "workspace.routes" })

/** Serialize a DetectedWorkspace into the standard API shape */
function serializeWorkspace(ws: Bridge.DetectedWorkspace) {
  return {
    type: ws.type,
    format: ws.format,
    path: ws.path,
    layered: ws.identity?.layered ?? false,
    name: ws.identity?.name,
    emoji: ws.identity?.emoji,
    vibe: ws.identity?.vibe,
    hasSoul: !!ws.identity?.soul,
    hasMemory: !!ws.identity?.memory,
    hasBrain: !!ws.identity?.brain,
    hasVoice: !!ws.identity?.voice,
    hasPolicy: !!ws.identity?.policy,
    agentID: ws.agentID,
  }
}

export function WorkspaceRoutes() {
  return new Hono()

    // ── GET /workspace — detect + summarize active workspace ──────────────
    .get(
      "/",
      describeRoute({
        summary: "Get active workspace",
        description: "Detect the active agent workspace (.gizzi/ or .openclaw/) and return its summary.",
        operationId: "workspace.get",
        responses: {
          200: { description: "Workspace summary or null", content: { "application/json": { schema: resolver(z.any()) } } },
        },
      }),
      async (c) => {
        const ws = await Bridge.detectWorkspace(Instance.directory).catch(() => null)
        if (!ws) return c.json(null)
        return c.json(serializeWorkspace(ws))
      },
    )

    // ── POST /workspace/init — create workspace ───────────────────────────
    .post(
      "/init",
      describeRoute({
        summary: "Initialize workspace",
        description: "Create a new .gizzi/ workspace. format=layered creates the full Allternit 5-layer structure (L1-COGNITIVE, L2-IDENTITY, L3-GOVERNANCE, L4-SKILLS). format=flat creates an OpenClaw-compatible flat structure (default).",
        operationId: "workspace.init",
        responses: {
          200: { description: "Workspace initialized", content: { "application/json": { schema: resolver(z.any()) } } },
        },
      }),
      validator("json", z.object({
        name: z.string().optional(),
        emoji: z.string().optional(),
        vibe: z.string().optional(),
        format: z.enum(["layered", "flat"]).optional(),
      }).optional()),
      async (c) => {
        const opts = c.req.valid("json") ?? {}
        const workspacePath = await Workspace.resolvePath(Instance.directory)

        if (opts.format === "layered") {
          await AgentWorkspace.initialize(path.dirname(workspacePath), { runner: "gizzi-code" })
        } else {
          await Workspace.init(workspacePath, opts as any)
        }

        clearWorkspaceCache()
        log.info("workspace initialized", { path: workspacePath, format: opts.format ?? "flat" })
        return c.json({ ok: true, path: workspacePath, format: opts.format ?? "flat" })
      },
    )

    // ── POST /workspace/import — import from OpenClaw ────────────────────
    .post(
      "/import",
      describeRoute({
        summary: "Import from OpenClaw",
        description: "Copy workspace files from ~/.openclaw/workspace/ into the active .gizzi/ workspace. Skips existing files unless force=true.",
        operationId: "workspace.import",
        responses: {
          200: { description: "Import result", content: { "application/json": { schema: resolver(z.any()) } } },
          400: { description: "OpenClaw not found", content: { "application/json": { schema: resolver(z.any()) } } },
        },
      }),
      validator("json", z.object({ force: z.boolean().optional() }).optional()),
      async (c) => {
        const opts = c.req.valid("json") ?? {}
        try {
          const result = await Workspace.importFromOpenClaw(undefined, opts as any)
          clearWorkspaceCache()
          return c.json(result)
        } catch (e: any) {
          return c.json({ error: e.message }, 400)
        }
      },
    )

    // ── GET /workspace/identity — full identity content ───────────────────
    .get(
      "/identity",
      describeRoute({
        summary: "Get workspace identity",
        description: "Return all identity file contents (SOUL.md, IDENTITY.md, USER.md, MEMORY.md, AGENTS.md, VOICE.md, POLICY.md, BRAIN.md) for the active workspace.",
        operationId: "workspace.identity.get",
        responses: {
          200: { description: "Identity files or null", content: { "application/json": { schema: resolver(z.any()) } } },
        },
      }),
      async (c) => {
        const ws = await Bridge.detectWorkspace(Instance.directory).catch(() => null)
        if (!ws?.identity) return c.json(null)
        const id = ws.identity
        return c.json({
          name: id.name,
          emoji: id.emoji,
          vibe: id.vibe,
          layered: id.layered,
          format: ws.format,
          files: {
            identity: id.identity,
            soul: id.soul,
            user: id.user,
            memory: id.memory,
            agents: id.agents,
            voice: id.voice,
            policy: id.policy,
            brain: id.brain,
          },
        })
      },
    )

    // ── PUT /workspace/identity — write an identity file ─────────────────
    .put(
      "/identity",
      describeRoute({
        summary: "Update identity file",
        description: "Write a single identity file (e.g. SOUL.md, USER.md, MEMORY.md) to the active workspace. For layered workspaces writes to the correct layer directory.",
        operationId: "workspace.identity.put",
        responses: {
          200: { description: "File written", content: { "application/json": { schema: resolver(z.any()) } } },
          400: { description: "No workspace found", content: { "application/json": { schema: resolver(z.any()) } } },
        },
      }),
      validator("json", z.object({
        file: z.enum(["SOUL.md", "IDENTITY.md", "USER.md", "MEMORY.md", "AGENTS.md", "VOICE.md", "POLICY.md", "BRAIN.md", "PLAYBOOK.md"]),
        content: z.string(),
      })),
      async (c) => {
        const { file, content } = c.req.valid("json")
        const ws = await Bridge.detectWorkspace(Instance.directory).catch(() => null)
        if (!ws) return c.json({ error: "No workspace found" }, 400)

        const targetPath = resolveFileTarget(ws, file)
        await fs.mkdir(path.dirname(targetPath), { recursive: true })
        await fs.writeFile(targetPath, content, "utf8")
        clearWorkspaceCache()
        log.info("identity file updated", { file, path: targetPath })
        return c.json({ ok: true, file, path: targetPath })
      },
    )

    // ── GET /workspace/layers — layer status ──────────────────────────────
    .get(
      "/layers",
      describeRoute({
        summary: "Get workspace layer status",
        description: "Return which of the 5 layers exist in the active workspace.",
        operationId: "workspace.layers",
        responses: {
          200: { description: "Layer status or null", content: { "application/json": { schema: resolver(z.any()) } } },
        },
      }),
      async (c) => {
        const ws = await Bridge.detectWorkspace(Instance.directory).catch(() => null)
        if (!ws) return c.json(null)

        const gizziDir = ws.path
        if (ws.format === "layered") {
          const [l1, l2, l3, l4, l5] = await Promise.all([
            Filesystem.exists(path.join(gizziDir, "L1-COGNITIVE")),
            Filesystem.exists(path.join(gizziDir, "L2-IDENTITY")),
            Filesystem.exists(path.join(gizziDir, "L3-GOVERNANCE")),
            Filesystem.exists(path.join(gizziDir, "L4-SKILLS")),
            Filesystem.exists(path.join(gizziDir, "L5-BUSINESS")),
          ])
          return c.json({
            format: "layered",
            layers: {
              cognitive: l1,
              identity: l2,
              governance: l3,
              skills: l4,
              business: l5,
            },
          })
        }

        // Flat format — check which anchor files exist
        const files = ["SOUL.md", "IDENTITY.md", "USER.md", "MEMORY.md", "AGENTS.md"]
        const exists = await Promise.all(files.map(f => Filesystem.exists(path.join(gizziDir, f))))
        return c.json({
          format: "flat",
          files: Object.fromEntries(files.map((f, i) => [f, exists[i]])),
        })
      },
    )

    // ── GET /workspace/memory — read memory entries ───────────────────────
    .get(
      "/memory",
      describeRoute({
        summary: "Get workspace memory",
        description: "Read memory entries from the active workspace. Returns MEMORY.md content and, for layered workspaces, the 50 most recent entries from memory.jsonl. Entries written since 12-05 carry a stable `id`; older ones are identified by their `ts`.",
        operationId: "workspace.memory.get",
        responses: {
          200: { description: "Memory content", content: { "application/json": { schema: resolver(z.any()) } } },
        },
      }),
      async (c) => {
        const ws = await Bridge.detectWorkspace(Instance.directory).catch(() => null)
        if (!ws?.identity) return c.json(null)

        const result: Record<string, any> = {
          memory_md: ws.identity.memory,
        }

        // For layered workspaces, also return recent jsonl entries
        if (ws.format === "layered") {
          const entries = await AgentWorkspace.readMemory(path.dirname(ws.path), { limit: 50 }).catch(() => [])
          result.entries = entries
        }

        return c.json(result)
      },
    )

    // ── POST /workspace/memory — append memory entry ──────────────────────
    .post(
      "/memory",
      describeRoute({
        summary: "Append memory entry",
        description: "Write a new memory entry to the workspace. For layered workspaces appends to memory.jsonl and updates MEMORY.md. For flat workspaces appends to MEMORY.md. The response `entry` carries the stable `id` the server gave it.",
        operationId: "workspace.memory.post",
        responses: {
          200: { description: "Entry written", content: { "application/json": { schema: resolver(z.any()) } } },
          400: { description: "No workspace", content: { "application/json": { schema: resolver(z.any()) } } },
        },
      }),
      validator("json", z.object({
        content: z.string(),
        type: z.enum(["observation", "decision", "lesson", "preference", "fact", "note"]).optional(),
        tags: z.array(z.string()).optional(),
      })),
      async (c) => {
        const { content, type = "note", tags = [] } = c.req.valid("json")
        const ws = await Bridge.detectWorkspace(Instance.directory).catch(() => null)
        if (!ws) return c.json({ error: "No workspace found" }, 400)

        // A stable id the client keeps for this entry (list positions shift as
        // entries are added and the 50-entry window slides).
        const entry = { id: `mem_${randomUUID().replace(/-/g, "")}`, ts: Date.now(), type, content, tags }

        if (ws.format === "layered") {
          await AgentWorkspace.appendMemory(path.dirname(ws.path), entry)
        } else {
          // Flat — append markdown entry to MEMORY.md
          const memPath = path.join(ws.path, "MEMORY.md")
          const line = `\n- [${new Date().toISOString()}] (${type}) ${content}\n`
          await fs.appendFile(memPath, line, "utf8").catch(async () => {
            await fs.writeFile(memPath, `# Memory\n${line}`, "utf8")
          })
        }

        clearWorkspaceCache()
        return c.json({ ok: true, entry })
      },
    )

    // ── POST /workspace/activate — write an agent identity to ~/.gizzi/ ──
    .post(
      "/activate",
      describeRoute({
        summary: "Activate agent workspace",
        description: "Write an agent's identity files to ~/.gizzi/, making it the active workspace for all gizzi-code sessions. Creates the workspace if it doesn't exist.",
        operationId: "workspace.activate",
        responses: {
          200: { description: "Activated", content: { "application/json": { schema: resolver(z.any()) } } },
        },
      }),
      validator("json", z.object({
        identity: z.string().optional(),
        soul: z.string().optional(),
        user: z.string().optional(),
        memory: z.string().optional(),
        agents: z.string().optional(),
        voice: z.string().optional(),
        policy: z.string().optional(),
        name: z.string().optional(),
        emoji: z.string().optional(),
        vibe: z.string().optional(),
        /** Platform agent ID — stored as .platform_agent_id so sessions can reference it */
        agentID: z.string().optional(),
      })),
      async (c) => {
        const body = c.req.valid("json")
        const globalGizzi = path.join(Global.Path.home, ".gizzi")
        await fs.mkdir(globalGizzi, { recursive: true })

        const write = async (file: string, content: string | undefined) => {
          if (!content) return
          await fs.writeFile(path.join(globalGizzi, file), content, "utf8")
        }

        await Promise.all([
          write("IDENTITY.md", body.identity),
          write("SOUL.md", body.soul),
          write("USER.md", body.user),
          write("MEMORY.md", body.memory),
          write("AGENTS.md", body.agents),
          write("VOICE.md", body.voice),
          write("POLICY.md", body.policy),
        ])

        // Persist the platform agent ID so sessions can pick it up
        if (body.agentID) {
          await fs.writeFile(path.join(globalGizzi, ".platform_agent_id"), body.agentID, "utf8")
        }

        clearWorkspaceCache()
        log.info("workspace activated", { name: body.name, agentID: body.agentID, path: globalGizzi })
        return c.json({ ok: true, path: globalGizzi, name: body.name, agentID: body.agentID })
      },
    )

    // ── GET /workspace/skills — list skills ───────────────────────────────
    .get(
      "/skills",
      describeRoute({
        summary: "List workspace skills",
        description: "Return all skills available in the active workspace, including those in L4-SKILLS/ for layered workspaces.",
        operationId: "workspace.skills",
        responses: {
          200: { description: "Skills list", content: { "application/json": { schema: resolver(z.any()) } } },
        },
      }),
      async (c) => {
        // All discovered skills from the skill runtime (includes .gizzi/skills, .openclaw/skills, etc.)
        const allSkills = await Skill.all().catch(() => [])
        return c.json(allSkills)
      },
    )
    .get("/registry", async (c) => c.json(await WorkspaceRegistry.list()))
    .post(
      "/registry",
      validator("json", z.object({ path: z.string(), name: z.string().optional() })),
      async (c) => c.json(await WorkspaceRegistry.register(c.req.valid("json"))),
    )
    .delete(
      "/registry/:workspaceID",
      validator("param", z.object({ workspaceID: z.string() })),
      async (c) => c.json(await WorkspaceRegistry.remove(c.req.valid("param").workspaceID)),
    )
}

/**
 * Resolve the absolute file path for a given identity file,
 * respecting the workspace format (layered vs flat).
 */
function resolveFileTarget(ws: Bridge.DetectedWorkspace, file: string): string {
  if (ws.format !== "layered") {
    return path.join(ws.path, file)
  }

  // Map files to their correct layer in the 5-layer structure
  const layerMap: Record<string, string> = {
    "IDENTITY.md": path.join(ws.path, "L2-IDENTITY", "IDENTITY.md"),
    "SOUL.md":     path.join(ws.path, "L2-IDENTITY", "SOUL.md"),
    "USER.md":     path.join(ws.path, "L2-IDENTITY", "USER.md"),
    "VOICE.md":    path.join(ws.path, "L2-IDENTITY", "VOICE.md"),
    "POLICY.md":   path.join(ws.path, "L2-IDENTITY", "POLICY.md"),
    "MEMORY.md":   path.join(ws.path, "L1-COGNITIVE", "memory", "MEMORY.md"),
    "BRAIN.md":    path.join(ws.path, "L1-COGNITIVE", "BRAIN.md"),
    "AGENTS.md":   path.join(ws.path, "L3-GOVERNANCE", "AGENTS.md"),
    "PLAYBOOK.md": path.join(ws.path, "L3-GOVERNANCE", "PLAYBOOK.md"),
  }

  return layerMap[file] ?? path.join(ws.path, file)
}
