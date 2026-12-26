import { showCapabilities, siteCapabilities } from '@/cli/apps/site-capabilities'
import type { LocalCommandCall } from '../../types/command.js'

export const call: LocalCommandCall = async args => {
  const words = args.trim().split(/\s+/).filter(Boolean)
  if (words[0] === 'setup') {
    if (words.length !== 2) return { type: 'text', value: 'Use /app setup <slug>' }
    try {
      const { setupStatus } = await import('@/cli/apps/setup')
      return { type: 'text', value: await setupStatus(words[1]) }
    } catch { return { type: 'text', value: 'Check your sign-in and choose an account app.' } }
  }
  if (words[0] === 'domains') {
    if (words.length !== 2) return { type: 'text', value: 'Use /app domains <slug>' }
    try {
      const { domainStatus } = await import('@/cli/apps/site-domains')
      return { type: 'text', value: await domainStatus(words[1]) }
    } catch { return { type: 'text', value: 'Check your sign-in and choose an app you own.' } }
  }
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
