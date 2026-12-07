/**
 * memory_update: change or forget ONE existing memory by id, in place.
 *
 * - about "user" (default): the user's Memory Drive, through
 *   MemoryService.update (entry ids only, never a whole topic file) and
 *   MemoryDrive.forget. `if_version` is required, as in memory_write, so a
 *   stale read is refused with the current text and version.
 * - about "self": an app bot's memory about itself (the bot's Memory tab),
 *   through allternit-api `/cowork/memory`. The id must be one of the calling
 *   bot's own memories (GET /cowork/memory?bot=<id>), so a bot never edits
 *   another bot's or the user's rows; then PATCH or DELETE /cowork/memory/:id.
 *   The bot comes from the calling session (appBotCaller), never from params.
 */
import z from "zod/v4"
import { Tool } from "@/runtime/tools/builtins/tool"
import { MemoryDrive } from "@/runtime/memory/drive/drive"
import { EntryVersionError } from "@/runtime/memory/drive/format"
import { MemoryService } from "@/runtime/memory/memory-service"
import { MemoryKernelAdapter } from "@/runtime/memory/kernel-adapter"
import { appBotCaller } from "@/runtime/bots/app-bot-routing"
import { PlatformApiError, PlatformSignedOutError, platformRequest } from "@/runtime/bots/platform-api"
import DESCRIPTION from "@/runtime/tools/builtins/memory-update.txt"

interface UpdateMetadata {
  id: string
  about: "user" | "self"
  path?: string
  version?: string
  conflict?: string
  refused?: boolean
  current?: string
  pending?: boolean
}

interface BotMemoryRow {
  id: string
  content: string
  type?: string | null
}

export const MemoryUpdateTool = Tool.define("memory_update", {
  description: DESCRIPTION,
  parameters: z.object({
    id: z.string().describe("The id of the existing memory (from memory_list, memory_recall or your context)."),
    action: z.enum(["update", "forget"]).default("update").describe("update (default) changes the memory; forget removes it."),
    text: z.string().optional().describe("update: the whole new fact, one plain sentence. Leave out to keep the text."),
    type: z
      .enum(["user", "feedback", "project", "reference"])
      .optional()
      .describe("update: the new type. Leave out to keep it."),
    topic: z.string().optional().describe("update, about user: move the memory to this topic file (e.g. 'preferences')."),
    if_version: z
      .string()
      .optional()
      .describe("about user: the version from memory_list or memory_recall. Required."),
    about: z
      .enum(["user", "self"])
      .default("user")
      .describe("'user' = a memory about the user (default). 'self' = your own memory as a bot (bots only)."),
  }),
  async execute(params, ctx) {
    const about = params.about ?? "user"
    const action = params.action ?? "update"
    const meta = (extra: Partial<UpdateMetadata> = {}): UpdateMetadata => ({ id: params.id, about, ...extra })
    const text = params.text?.trim()
    if (action === "update" && !text && !params.type && !params.topic) {
      throw new Error("Pass what to change: text, type or topic.")
    }
    if (about === "self") return updateSelf({ ...params, text, about, action }, ctx.sessionID, meta)

    try {
      if (action === "forget") {
        const { found, result } = await MemoryDrive.forget(params.id, {
          sessionId: ctx.sessionID,
          ifVersion: params.if_version,
          requireVersion: true,
        })
        if (!found) return notFound(params.id, meta)
        MemoryKernelAdapter.report("forgot", "Removed 1 memory", [{ text: params.id }], ctx.sessionID)
        return { title: "Memory forgotten", output: `Forgot ${params.id}.${syncNote(result)}`, metadata: meta({ pending: !!result?.pending }) }
      }

      const updated = await MemoryService.update(params.id, { type: params.type }, text ?? "", {
        sessionId: ctx.sessionID,
        topic: params.topic,
        ifVersion: params.if_version,
        requireVersion: true,
        entryOnly: true,
      })
      if (!updated) return notFound(params.id, meta)
      if (updated.result.changed) {
        MemoryKernelAdapter.report("saved", `Updated: ${updated.body}`, [{ text: updated.body }], ctx.sessionID)
      }
      const where = `${updated.filename} (id: ${updated.name}${updated.version ? `; version: ${updated.version}` : ""})`
      const conflict = updated.conflict
        ? ` Another device changed this memory at the same time, so its text stays under ${updated.name} and yours was kept as ${updated.conflict} (marked conflict_of). Tell the user which one to keep if it matters.`
        : ""
      return {
        title: updated.conflict ? "Memory kept beside a newer one" : updated.result.changed ? "Memory updated" : "Memory unchanged",
        output: `Updated ${where}: ${updated.body}${conflict}${syncNote(updated.result)}`,
        metadata: meta({
          path: updated.filename,
          version: updated.version,
          conflict: updated.conflict,
          pending: updated.result.pending,
        }),
      }
    } catch (error) {
      if (error instanceof EntryVersionError) {
        return {
          title: "Memory edit refused",
          output: [
            error.reason === "missing"
              ? `Refused: changing memory ${error.id} needs its version.`
              : `Refused: memory ${error.id} changed since you read it.`,
            `Current text: ${error.current}`,
            `Current version: ${error.version}`,
            "Check that your change still applies to the current text, then retry with this version as if_version.",
          ].join("\n"),
          metadata: meta({ refused: true, current: error.current, version: error.version }),
        }
      }
      throw error
    }
  },
})

async function updateSelf(
  params: { id: string; action: "update" | "forget"; text?: string; type?: string; topic?: string },
  sessionID: string,
  meta: (extra?: Partial<UpdateMetadata>) => UpdateMetadata,
) {
  const caller = await appBotCaller(sessionID)
  if (!caller?.id) {
    return {
      title: "Not a bot",
      output: 'about: "self" is only for a bot\'s own memory, and this chat is not a bot\'s. Use about: "user".',
      metadata: meta({ refused: true }),
    }
  }
  if (params.topic) {
    return {
      title: "Memory edit refused",
      output: "A bot's own memories have no topics. Leave topic out.",
      metadata: meta({ refused: true }),
    }
  }
  try {
    const { memories } = await platformRequest<{ memories?: BotMemoryRow[] }>(
      "GET",
      `/api/v1/cowork/memory?bot=${encodeURIComponent(caller.id)}&limit=200`,
      undefined,
      { timeoutMs: 10_000 },
    )
    const own = memories ?? []
    const found = own.find((m) => m.id === params.id)
    if (!found) {
      const list = own.slice(0, 30).map((m) => `- ${m.content} (id: ${m.id})`)
      return {
        title: "Memory not found",
        output: [`${params.id} is not one of your own memories. Nothing changed.`, ...(list.length ? ["Your memories:", ...list] : ["You have no memories of your own yet."])].join("\n"),
        metadata: meta({ refused: true }),
      }
    }
    const path = `/api/v1/cowork/memory/${encodeURIComponent(params.id)}`
    if (params.action === "forget") {
      await platformRequest("DELETE", path, undefined, { timeoutMs: 10_000 })
      return { title: "Memory forgotten", output: `Forgot your memory ${params.id}: ${found.content}`, metadata: meta({ current: found.content }) }
    }
    await platformRequest(
      "PATCH",
      path,
      { ...(params.text ? { content: params.text } : {}), ...(params.type ? { type: params.type } : {}) },
      { timeoutMs: 10_000 },
    )
    const now = params.text ?? found.content
    return { title: "Memory updated", output: `Updated your memory ${params.id}: ${now}`, metadata: meta({ current: now }) }
  } catch (error) {
    if (error instanceof PlatformSignedOutError) {
      return { title: "Memory not updated", output: "This runtime isn't connected to your Allternit account, so a bot's own memory can't be reached.", metadata: meta({ refused: true }) }
    }
    if (error instanceof PlatformApiError && [400, 404, 422].includes(error.status)) {
      return { title: "Memory edit refused", output: error.message, metadata: meta({ refused: true }) }
    }
    throw error
  }
}

function notFound(id: string, meta: (extra?: Partial<UpdateMetadata>) => UpdateMetadata) {
  return {
    title: "Memory not found",
    output: `No memory with id ${id}. Find it with memory_list or memory_recall, or save a new one with memory_write.`,
    metadata: meta({ refused: true }),
  }
}

function syncNote(result?: { pending: boolean; error?: string }): string {
  if (!result?.pending) return ""
  return ` Saved locally; not synced yet${result.error ? ` (${result.error})` : ""}. gizzi retries next session.`
}
