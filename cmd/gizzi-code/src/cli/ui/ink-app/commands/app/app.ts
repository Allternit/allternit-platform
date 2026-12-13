import { showCapabilities, siteCapabilities } from '@/cli/apps/site-capabilities'
import type { LocalCommandCall } from '../../types/command.js'

export const call: LocalCommandCall = async args => {
  const words = args.trim().split(/\s+/).filter(Boolean)
  if (words[0] === 'capabilities') words.shift()
  const copy = words.at(-1) === '--copy'
  if (copy) words.pop()
  if (words.length > 1 || (copy && !words.length)) {
    return { type: 'text', value: 'Use /app capabilities [id] [--copy]' }
  }
  try {
    return { type: 'text', value: await showCapabilities(await siteCapabilities(), words[0], copy, false, '/app capabilities') }
  } catch (error) {
    return { type: 'text', value: error instanceof Error ? error.message : 'Unable to load the catalog. Retry /app capabilities.' }
  }
}
