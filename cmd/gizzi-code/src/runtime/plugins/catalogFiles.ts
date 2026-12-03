/**
 * Files of the Allternit Catalog (the platform repo's catalog/ folder): the
 * generated catalog.json, the generated .claude-plugin/marketplace.json and
 * every file under plugins/. Kept dependency-free on purpose: the production
 * build (script/build-production.js, catalogEmbedPlugin) imports walkCatalog()
 * to inline the snapshot into the binary and replaces readCatalog() with it,
 * because a compiled binary has no source tree to read.
 */
import fs from "fs"
import path from "path"
import { createHash } from "crypto"

export type CatalogFile = { path: string; data: string; encoding: "utf8" | "base64" }
export type CatalogSnapshot = {
  /** Content hash of every file; changes exactly when the catalog changes. */
  version: string
  /** Parsed catalog.json (catalog/schema.json → $defs.catalog). */
  catalog: CatalogJson
  /** marketplace.json and plugins/**, paths relative to the catalog root. */
  files: CatalogFile[]
}

export type CatalogJsonPlugin = {
  id: string
  name: string
  displayName: string
  description: string
  version: string
  author: string
  licence: string
  origin: string
  defaultOn: boolean
  category: string
  reviewGate: boolean
  path: string
  skills: { name: string; description: string; path: string }[]
  commands: { name: string; description: string; path: string }[]
  agents: { name: string; description: string; path: string }[]
  hooks: boolean
  mcp: { name: string; url?: string; command?: string }[]
  counts: { skills: number; commands: number; agents: number }
}
export type CatalogJson = { schemaVersion: number; plugins: CatalogJsonPlugin[] }

const TEXT = /\.(md|txt|js|mjs|cjs|ts|json|html|css|py|sh|svg|toml|yaml|yml)$|(^|\/)(LICENSE|NOTICE)$/i
const SKIP = new Set(["node_modules", ".DS_Store", "__pycache__"])

/** cmd/gizzi-code/src/runtime/plugins → repo root → catalog/ */
export const CATALOG_DIR = path.resolve(import.meta.dir, "..", "..", "..", "..", "..", "catalog")

export function walkCatalog(root = CATALOG_DIR): CatalogSnapshot | null {
  const catalogJson = path.join(root, "catalog.json")
  const marketplace = path.join(root, ".claude-plugin", "marketplace.json")
  if (!fs.existsSync(catalogJson) || !fs.existsSync(marketplace)) return null
  const files: CatalogFile[] = []
  const add = (relPath: string) => {
    const abs = path.join(root, relPath)
    if (TEXT.test(relPath)) files.push({ path: relPath, data: fs.readFileSync(abs, "utf8"), encoding: "utf8" })
    else files.push({ path: relPath, data: fs.readFileSync(abs).toString("base64"), encoding: "base64" })
  }
  const walk = (rel: string) => {
    for (const entry of fs.readdirSync(path.join(root, rel)).sort()) {
      if (SKIP.has(entry)) continue
      const relPath = `${rel}/${entry}`
      const stat = fs.lstatSync(path.join(root, relPath))
      if (stat.isSymbolicLink()) continue
      if (stat.isDirectory()) walk(relPath)
      else add(relPath)
    }
  }
  add(".claude-plugin/marketplace.json")
  if (fs.existsSync(path.join(root, "plugins"))) walk("plugins")
  const hash = createHash("sha256")
  for (const file of files) hash.update(file.path).update("\0").update(file.data).update("\0")
  return {
    version: hash.digest("hex").slice(0, 16),
    catalog: JSON.parse(fs.readFileSync(catalogJson, "utf8")) as CatalogJson,
    files,
  }
}

/** Replaced by the inlined snapshot in production builds. */
export function readCatalog(): CatalogSnapshot | null {
  return walkCatalog()
}
