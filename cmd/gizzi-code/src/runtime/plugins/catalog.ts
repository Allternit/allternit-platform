/**
 * The Allternit Catalog on this computer.
 *
 * The catalog folder is a Gizzi directory marketplace named "allternit"
 * (catalog/README.md, "How a computer installs the catalog"). allternit-api
 * does the same steps in Rust, with the same paths and keys:
 *
 *   1. Copy the bundled catalog (.claude-plugin/marketplace.json + plugins/) to
 *      ~/.gizzi/allternit-catalog/ with a .catalog-version stamp; rewrite it when
 *      the bundled version differs. The stamp is the content hash both sides
 *      compute the same way (catalogFiles.ts contentHash).
 *   2. Register it: userSettings extraKnownMarketplaces.allternit =
 *      { source: { source: "directory", path: <that folder> } }, plus the
 *      known_marketplaces.json entry the plugin loader reads.
 *   3. Add = enabledPlugins["<id>@allternit"] = true; remove = false (the folder stays).
 *   4. First run: every defaultOn plugin is set true only when its key is absent,
 *      so a plugin someone removed stays removed.
 */
import fs from "fs/promises"
import path from "path"
import { getGizziConfigHomeDir } from "@/shared/utils/envUtils"
import {
  getSettingsFilePathForSource,
  getSettingsForSource,
  updateSettingsForSource,
} from "@/shared/utils/settings/settings"
import { addMarketplaceSource, loadKnownMarketplacesConfig } from "@/shared/utils/plugins/marketplaceManager"
import { readCatalog, type CatalogJsonPlugin, type CatalogSnapshot } from "@/runtime/plugins/catalogFiles"

export const CATALOG_MARKETPLACE = "allternit"
const STAMP = ".catalog-version"

export type CatalogEntry = CatalogJsonPlugin & { installed: boolean }

export function catalogDir(): string {
  return path.join(getGizziConfigHomeDir(), "allternit-catalog")
}

export function pluginKey(id: string): string {
  return `${id}@${CATALOG_MARKETPLACE}`
}

function snapshot(): CatalogSnapshot {
  const snap = readCatalog()
  if (!snap) throw new Error("This build of gizzi has no Allternit catalog bundled.")
  return snap
}

function enabledPlugins(): Record<string, unknown> {
  return (getSettingsForSource("userSettings")?.enabledPlugins ?? {}) as Record<string, unknown>
}

function writeSettings(patch: Parameters<typeof updateSettingsForSource>[1]): void {
  const { error } = updateSettingsForSource("userSettings", patch)
  if (error) throw error
}

/**
 * Fast start-up check, run on every gizzi start: .catalog-version (the content
 * hash allternit-api also writes) equal to the bundled version means the copy
 * is current; .gizzi-settings-checked holding settings.json's mtime means the
 * keys were checked since its last change. Both → no copy, no settings read
 * or write: two tiny reads and one stat. The marker sits in the copy, so a
 * rewrite of the copy (by either side) forces one settings check.
 */
const CHECKED = ".gizzi-settings-checked"

async function readSmall(file: string): Promise<string> {
  return (await fs.readFile(file, "utf8").catch(() => "")).trim()
}

async function settingsMtime(): Promise<string> {
  const file = getSettingsFilePathForSource("userSettings")
  const stat = file ? await fs.stat(file).catch(() => null) : null
  return stat ? String(stat.mtimeMs) : "0"
}

/** Step 1: write the copy in a temp folder and swap it in, so no reader sees half a catalog. */
async function writeCatalogCopy(snap: CatalogSnapshot): Promise<void> {
  const dir = catalogDir()
  const staging = `${dir}.tmp-${process.pid}-${Date.now()}`
  try {
    for (const file of snap.files) {
      const target = path.join(staging, file.path)
      await fs.mkdir(path.dirname(target), { recursive: true })
      await fs.writeFile(target, file.encoding === "base64" ? Buffer.from(file.data, "base64") : file.data)
    }
    await fs.writeFile(path.join(staging, STAMP), snap.version)
    const old = `${dir}.old-${process.pid}-${Date.now()}`
    await fs.rename(dir, old).catch(() => undefined)
    await fs.rename(staging, dir)
    await fs.rm(old, { recursive: true, force: true })
  } catch (error) {
    await fs.rm(staging, { recursive: true, force: true })
    throw error
  }
}

/** Step 2. */
export async function registerCatalogMarketplace(): Promise<void> {
  const dir = catalogDir()
  const source = { source: "directory" as const, path: dir }
  const declared = getSettingsForSource("userSettings")?.extraKnownMarketplaces?.[CATALOG_MARKETPLACE] as
    | { source?: { source?: string; path?: string } }
    | undefined
  if (declared?.source?.source !== "directory" || declared.source.path !== dir) {
    writeSettings({ extraKnownMarketplaces: { [CATALOG_MARKETPLACE]: { source } } } as never)
  }
  const known = await loadKnownMarketplacesConfig()
  const entry = known[CATALOG_MARKETPLACE]
  if (!entry || entry.installLocation !== dir) await addMarketplaceSource(source)
}

/**
 * Steps 1, 2 and 4. Runs on every gizzi start, so the usual case is a no-op:
 * stamp and settings.json mtime both match → return. Otherwise it copies only
 * when the version differs, and writes settings only for keys that are missing.
 * Returns the ids it turned on.
 */
export async function ensureCatalog(): Promise<string[]> {
  const snap = snapshot()
  const dir = catalogDir()
  const [version, checked, mtime] = await Promise.all([
    readSmall(path.join(dir, STAMP)),
    readSmall(path.join(dir, CHECKED)),
    settingsMtime(),
  ])
  if (version === snap.version && checked === mtime) return []

  if (version !== snap.version) await writeCatalogCopy(snap)
  await registerCatalogMarketplace()
  const current = enabledPlugins()
  const seed: Record<string, boolean> = {}
  for (const plugin of snap.catalog.plugins) {
    if (plugin.defaultOn && !(pluginKey(plugin.id) in current)) seed[pluginKey(plugin.id)] = true
  }
  if (Object.keys(seed).length > 0) writeSettings({ enabledPlugins: seed })
  await fs.writeFile(path.join(dir, CHECKED), await settingsMtime())
  return Object.keys(seed).map((key) => key.slice(0, -(CATALOG_MARKETPLACE.length + 1)))
}

export function listCatalog(): CatalogEntry[] {
  const current = enabledPlugins()
  return snapshot().catalog.plugins.map((plugin) => ({
    ...plugin,
    installed: current[pluginKey(plugin.id)] === true,
  }))
}

export function findCatalogPlugin(id: string): CatalogJsonPlugin | undefined {
  return snapshot().catalog.plugins.find((plugin) => plugin.id === id)
}

/** Step 3: add. */
export async function addCatalogPlugin(id: string): Promise<void> {
  if (!findCatalogPlugin(id)) throw new Error(`No plugin "${id}" in the Allternit catalog. See: gizzi plugin catalog`)
  await ensureCatalog()
  writeSettings({ enabledPlugins: { [pluginKey(id)]: true } })
}

/** Step 3: remove. Sets false, so first-run seeding never turns it back on. */
export async function removeCatalogPlugin(id: string): Promise<void> {
  if (!findCatalogPlugin(id)) throw new Error(`No plugin "${id}" in the Allternit catalog. See: gizzi plugin catalog`)
  await ensureCatalog()
  writeSettings({ enabledPlugins: { [pluginKey(id)]: false } })
}
