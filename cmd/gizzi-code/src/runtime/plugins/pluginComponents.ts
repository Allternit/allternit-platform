/**
 * Commands and agents of enabled plugins, for runtime sessions (`gizzi run`,
 * Desktop, web). Follows the TUI's load path: the same plugin loader
 * (loadAllPluginsCacheOnly: marketplace plugins such as the Allternit catalog,
 * plus --plugin-dir), the same folders (commandsPath/agentsPath and the
 * manifest's extra paths), the same walk (walkPluginMarkdown) and the same
 * names as loadPluginCommands / loadPluginAgents: "<plugin>:<name>", with
 * subfolders as extra ":" segments. Skills load in src/runtime/skills/skill.ts.
 */
import path from "path"
import fs from "fs/promises"
import { loadAllPluginsCacheOnly } from "@/shared/utils/plugins/pluginLoader"
import { walkPluginMarkdown } from "@/shared/utils/plugins/walkPluginMarkdown"
import { substitutePluginVariables } from "@/shared/utils/plugins/pluginOptionsStorage"
import { ConfigMarkdown } from "@/runtime/context/config/markdown"
import { Log } from "@/shared/util/log"

const log = Log.create({ service: "plugin-components" })

export type PluginMarkdown = {
  /** "<plugin>:<name>" */
  name: string
  plugin: string
  file: string
  data: Record<string, unknown>
  /** Body with ${GIZZI_PLUGIN_ROOT} / ${GIZZI_PLUGIN_DATA} filled in. */
  body: string
}

const SKILL_MD = /^skill\.md$/i

export async function pluginMarkdown(kind: "commands" | "agents"): Promise<PluginMarkdown[]> {
  const plugins = await loadAllPluginsCacheOnly()
    .then((result) => result.enabled)
    .catch((error) => {
      log.warn("failed to load plugins", { kind, error })
      return []
    })
  const out: PluginMarkdown[] = []
  for (const plugin of plugins) {
    const roots =
      kind === "commands"
        ? [plugin.commandsPath, ...(plugin.commandsPaths ?? [])]
        : [plugin.agentsPath, ...(plugin.agentsPaths ?? [])]
    const add = async (file: string, namespace: string[]) => {
      // A commands/<name>/SKILL.md is the command <name>, as in the TUI.
      const isSkill = kind === "commands" && SKILL_MD.test(path.basename(file))
      const base = isSkill ? namespace[namespace.length - 1] : path.basename(file).replace(/\.md$/i, "")
      const ns = isSkill ? namespace.slice(0, -1) : namespace
      if (!base) return
      const md = await ConfigMarkdown.parse(file).catch((error) => {
        log.warn("skipping plugin markdown with invalid frontmatter", { file, error })
        return undefined
      })
      if (!md) return
      out.push({
        name: [plugin.name, ...ns, base].join(":"),
        plugin: plugin.name,
        file,
        data: (md.data ?? {}) as Record<string, unknown>,
        body: substitutePluginVariables(md.content.trim(), plugin),
      })
    }
    for (const root of roots) {
      if (!root) continue
      const stat = await fs.stat(root).catch(() => null)
      if (!stat) continue
      if (stat.isFile()) {
        if (root.toLowerCase().endsWith(".md")) await add(root, [])
        continue
      }
      await walkPluginMarkdown(root, add, { stopAtSkillDir: kind === "commands", logLabel: kind })
    }
  }
  return out.sort((a, b) => a.name.localeCompare(b.name))
}

export function frontmatterString(data: Record<string, unknown>, key: string): string | undefined {
  const value = data[key]
  return typeof value === "string" && value.trim() ? value.trim() : undefined
}
