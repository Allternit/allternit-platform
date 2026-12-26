import { lstatSync, realpathSync } from 'fs'
import { basename, dirname, join, normalize } from 'path'
import { getOriginalCwd, getSessionId, getSessionProjectDir } from '../bootstrap/state.js'
import { getProjectDir } from './projectDir.js'

/** getTranscriptPath() of sessionStorage.ts. That module loads every command, and
 * the permission rules import this one. */
const transcript = () => join(getSessionProjectDir() ?? getProjectDir(getOriginalCwd()), `${getSessionId()}.jsonl`)

/** The one file Lean's model may change without a path prompt. */
export const leanContextFile = () => join(`${transcript()}.context`, 'context.json')
/** Kept outside that folder: the model may not change what gizzi recorded about it. */
export const leanContextStateFile = () => `${transcript()}.context-state.json`

/** The folder or a file right inside it. Never through a link the model could have
 * put there, but also when the config folder itself is reached through one. */
export function isLeanContextPath(path: string) {
  const directory = dirname(leanContextFile())
  const target = normalize(path)
  const name = basename(directory)
  if (basename(target) !== name && basename(dirname(target)) !== name) return false
  try {
    if (lstatSync(directory).isSymbolicLink()) return false
    const folders = [directory, realpathSync(directory)]
    if (folders.includes(target)) return true
    if (!folders.includes(dirname(target))) return false
  } catch {
    return false
  }
  try {
    return lstatSync(target).isFile()
  } catch (error) {
    // A new file, such as the temporary one of `jq ... > new && mv new context.json`.
    return (error as NodeJS.ErrnoException).code === 'ENOENT'
  }
}
