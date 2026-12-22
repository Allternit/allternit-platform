import { spawn } from 'node:child_process'
import { getSessionId } from '../bootstrap/state.js'
import { sidecarBaseUrl } from './localVoiceSTT.js'

let enabledFor: string | undefined
let playing: AbortController | undefined

export function stopPlayback() {
  playing?.abort()
  playing = undefined
}

export function setSpokenReplies(enabled: boolean) {
  stopPlayback()
  enabledFor = enabled ? getSessionId() : undefined
}

export function localSpeechUrl(): string | undefined {
  try {
    const url = new URL(sidecarBaseUrl())
    if (url.protocol !== 'http:' || !['127.0.0.1', '[::1]', 'localhost'].includes(url.hostname) ||
      url.username || url.password || url.pathname !== '/' || url.search || url.hash) return
    return url.origin
  } catch { return }
}

export async function playReply(session: string, reply: string, failed: () => void) {
  const text = reply.trim()
  if (enabledFor !== session || session !== getSessionId() || !text || text.length > 960 ||
      text.includes('```') || text.includes('~~~')) return
  stopPlayback()
  const controller = playing = new AbortController()
  const timeout = setTimeout(() => controller.abort(), 120_000)
  try {
    const base = localSpeechUrl()
    if (!base) throw new Error()
    const response = await fetch(base + '/v1/tts', {
      method: 'POST', redirect: 'error', signal: controller.signal,
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ text, format: 'wav' }),
    })
    if (!response.ok || !response.body) throw new Error()
    const reader = response.body.getReader()
    const parts: Buffer[] = []
    let size = 0
    for (;;) {
      const chunk = await reader.read()
      if (chunk.done) break
      size += chunk.value.length
      if (size > 16 * 1024 * 1024) { await reader.cancel(); throw new Error() }
      parts.push(Buffer.from(chunk.value))
    }
    const wav = Buffer.concat(parts)
    if (wav.toString('ascii', 0, 4) !== 'RIFF' || wav.toString('ascii', 8, 12) !== 'WAVE') throw new Error()
    if (controller.signal.aborted || session !== getSessionId()) return
    await new Promise<void>((resolve, reject) => {
      const player = spawn('ffplay', ['-nodisp', '-autoexit', '-loglevel', 'error', '-f', 'wav', '-i', 'pipe:0'],
        { stdio: ['pipe', 'ignore', 'ignore'], signal: controller.signal })
      player.once('error', reject)
      player.once('close', code => code === 0 ? resolve() : reject())
      player.stdin.on('error', reject)
      player.stdin.end(wav)
    })
  } catch {
    if (playing === controller && session === getSessionId()) failed()
  } finally {
    clearTimeout(timeout)
    if (playing === controller) playing = undefined
  }
}
