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
  if (words[0] === 'updates' || words[0] === 'publish' || words[0] === 'undo') {
    if (words.length !== 2) return { type: 'text', value: `Use /app ${words[0]} <slug>` }
    try {
      const apps = await import('@/cli/apps/client')
      const value =
        words[0] === 'publish' ? await apps.publishPending(words[1])
        : words[0] === 'undo' ? await apps.undoUpdate(words[1])
        : apps.formatUpdates(words[1], await apps.appUpdates(words[1]))
      return { type: 'text', value }
    } catch (error) {
      return { type: 'text', value: error instanceof Error ? error.message : 'Check your sign-in and choose an app you own.' }
    }
  }
  if (words[0] === 'domains') {
    const check = words.includes('--check')
    const rest = words.filter(word => word !== '--check')
    if (rest.length !== 2) return { type: 'text', value: 'Use /app domains <slug> [--check]' }
    try {
      const { domainStatus } = await import('@/cli/apps/site-domains')
      return { type: 'text', value: await domainStatus(rest[1], check) }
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
