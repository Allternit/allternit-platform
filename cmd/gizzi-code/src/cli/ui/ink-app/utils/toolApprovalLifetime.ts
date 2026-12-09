/** Cancel a pending approval without letting a later UI response dispatch a tool. */
export function untilToolAbort<T>(signal: AbortSignal, work: () => Promise<T>): Promise<T> {
  if (signal.aborted) return Promise.reject(signal.reason ?? new Error('Tool cancelled'))
  return new Promise<T>((resolve, reject) => {
    const abort = () => reject(signal.reason ?? new Error('Tool cancelled'))
    signal.addEventListener('abort', abort, { once: true })
    Promise.resolve().then(() => {
      if (signal.aborted) throw signal.reason ?? new Error('Tool cancelled')
      return work()
    }).then(value => {
      if (signal.aborted) abort()
      else resolve(value)
    }, reject).finally(() => signal.removeEventListener('abort', abort))
  })
}
