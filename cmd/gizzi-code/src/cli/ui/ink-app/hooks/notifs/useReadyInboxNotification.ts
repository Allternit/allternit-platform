import { useStartupNotification } from './useStartupNotification'

/**
 * Session start: one line when something new is ready for the person
 * ("N ready for you · /inbox to review"). Silent on an older runtime
 * (404/503), when signed out, or when nothing is newer than the seen marker.
 */
export function useReadyInboxNotification(): void {
  useStartupNotification(async () => {
    const [{ fetchReadyInbox }, { readyLine }] = await Promise.all([
      import('@/runtime/services/api/inbox-ready'),
      import('../../components/answerCardModel'),
    ])
    const ready = await fetchReadyInbox()
    // Missing `ready` gives null: show nothing, never count with seenSeq = 0.
    const text = ready ? readyLine(ready.ready) : null
    return text ? { key: 'inbox-ready', text, color: 'suggestion', priority: 'medium', timeoutMs: 15_000 } : null
  })
}
