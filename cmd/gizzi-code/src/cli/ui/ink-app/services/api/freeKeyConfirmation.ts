// Only the interactive shell registers this callback. No listener means wait.
type Listener = (name: string, disclosure: string, signal?: AbortSignal) => Promise<boolean>
let listener: Listener | undefined

export function registerFreeKeyConfirmation(next: Listener) {
  listener = next
  return () => { if (listener === next) listener = undefined }
}

export const confirmFreeKey: Listener = (name, disclosure, signal) =>
  listener?.(name, disclosure, signal) ?? Promise.resolve(false)
