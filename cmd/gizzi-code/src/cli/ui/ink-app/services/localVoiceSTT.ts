// Local speech-to-text through the Allternit voice-service sidecar
// (services/voice: Silero VAD + Moonshine/Parakeet on sherpa-onnx, models
// download on first use). Never talks to Anthropic voice_stream.
// The language and error rules are services/voice/spec/API.md "TinyASR contract".

import { SPEECH } from '../../../../runtime/speech/catalog.js'

const DEFAULT_SIDECAR = 'http://127.0.0.1:8001'
const SAMPLE_RATE = 16_000
const CHANNELS = 1

export function sidecarBaseUrl(): string {
  return (
    process.env.ALLTERNIT_VOICE_URL ||
    process.env.VOICE_URL ||
    DEFAULT_SIDECAR
  ).replace(/\/+$/, '')
}

export async function isSidecarHealthy(timeoutMs = 1500): Promise<boolean> {
  try {
    const response = await fetch(`${sidecarBaseUrl()}/health`, {
      signal: AbortSignal.timeout(timeoutMs),
    })
    return response.ok
  } catch {
    return false
  }
}

export async function isLocalVoiceAvailable(): Promise<boolean> {
  return isSidecarHealthy()
}

const TINYASR = SPEECH.localStt.tinyasr

function normalizeTag(tag: string): string {
  return tag.replaceAll('_', '-').toLowerCase()
}

function languageName(code: string, locale = 'en'): string | undefined {
  try {
    const name = new Intl.DisplayNames([locale], { type: 'language', fallback: 'none' })
      .of(code.split(/[-_]/)[0]!)
    return name || undefined
  } catch {
    return undefined
  }
}

// The language setting is free text ("spanish", "Español"), so map names to codes.
function languageFromName(value: string): string | undefined {
  const codes = new Set(
    [...Object.keys(TINYASR.languagePack), ...Object.keys(SPEECH.defaultManagedRoutes)]
      .map(code => code.split('-')[0]!),
  )
  const names = new Map<string, string>([['farsi', 'fa'], ['mandarin', 'zh']])
  for (const code of codes) {
    for (const name of [languageName(code), languageName(code, code)]) {
      if (name) names.set(name.toLowerCase(), code)
    }
  }
  const text = value.toLowerCase()
  const plain = text.replace(/\(.*?\)/g, '').trim()
  for (const candidate of [text, plain, ...plain.split(/\s+/)]) {
    const code = names.get(candidate)
    if (code) return code
  }
  return undefined
}

function systemLocale(): string | undefined {
  try {
    return Intl.DateTimeFormat().resolvedOptions().locale
  } catch {
    return undefined
  }
}

// A locale is reduced by alias, else to its base code: ar-EG -> ar, zh-TW -> zh-Hant.
function reduceLocale(locale: string): string {
  const parts = normalizeTag(locale).split('-')
  const aliases = Object.entries(TINYASR.languageAliases)
  for (let length = parts.length; length > 0; length--) {
    const prefix = parts.slice(0, length).join('-')
    const match = aliases.find(([alias]) => normalizeTag(alias) === prefix)
    if (match) return match[1]
  }
  return parts[0]!
}

/**
 * The language to send with a recording: the person's setting, else the system
 * locale. A code they typed (including a variant such as ar-EG) is sent as is.
 */
export function speechLanguage(
  setting: string | undefined,
  locale: string | undefined = systemLocale(),
): string {
  const value = setting?.trim()
  if (value) {
    const named = languageFromName(value)
    if (named) return named
    return value
  }
  return locale ? reduceLocale(locale) : 'en'
}

export function pcm16leToWav(
  pcm: Buffer,
  sampleRate = SAMPLE_RATE,
  channels = CHANNELS,
): Buffer {
  if (pcm.length >= 12 && pcm.subarray(0, 4).toString() === 'RIFF') {
    return pcm
  }
  const dataLen = pcm.length
  const header = Buffer.alloc(44)
  header.write('RIFF', 0)
  header.writeUInt32LE(36 + dataLen, 4)
  header.write('WAVE', 8)
  header.write('fmt ', 12)
  header.writeUInt32LE(16, 16)
  header.writeUInt16LE(1, 20)
  header.writeUInt16LE(channels, 22)
  header.writeUInt32LE(sampleRate, 24)
  header.writeUInt32LE(sampleRate * channels * 2, 28)
  header.writeUInt16LE(channels * 2, 32)
  header.writeUInt16LE(16, 34)
  header.write('data', 36)
  header.writeUInt32LE(dataLen, 40)
  return Buffer.concat([header, pcm])
}

type VoiceServiceError = {
  code?: string
  language?: string
  pack?: string
  pct?: number | null
  size_bytes?: number | null
  retry_after_secs?: number
}

export type TranscribeOptions = {
  /** Plain status lines while a speech pack downloads and once it is ready. */
  onStatus?: (message: string, phase: 'downloading' | 'ready') => void
  signal?: AbortSignal
}

const DOWNLOAD_WAIT_LIMIT_MS = 15 * 60_000

// The Moonshine `small` pack is English whatever language was asked for.
function heardLanguage(pack: string | undefined, language: string): string | undefined {
  if (pack === 'small') return 'English'
  if (pack?.startsWith('tinyasr-')) return languageName(language)
  return undefined
}

function downloadMessage(error: VoiceServiceError, language: string): string {
  const name = heardLanguage(error.pack, language)
  const parts = [name ? `Getting ${name} speech` : 'Getting speech']
  if (typeof error.size_bytes === 'number') {
    parts.push(`${Math.round(error.size_bytes / 1_000_000)} MB`)
  }
  if (typeof error.pct === 'number') parts.push(`${Math.round(error.pct * 100)}%`)
  return parts.join('  ')
}

function readyMessage(pack: string | undefined, language: string): string {
  const url = new URL(sidecarBaseUrl())
  const where = ['127.0.0.1', 'localhost', '[::1]'].includes(url.hostname)
    ? 'on this computer'
    : 'with the configured Speech service'
  const name = heardLanguage(pack, language)
  return `Listening ${where}${name ? ` (${name})` : ''}`
}

function languageErrorMessage(error: VoiceServiceError, language: string): string | undefined {
  const sent = error.language ?? language
  if (error.code === 'language_unknown') {
    return 'Could not tell which language you spoke. Set your language in /config and try again.'
  }
  if (error.code !== 'language_unavailable') return undefined
  if (sent.toLowerCase() === 'ku') {
    return 'Choose which Kurdish you speak: set your language in /config to ku-Kurmanji or ku-Sorani.'
  }
  const name = languageName(sent) ?? sent
  return `${name} speech is not available on this computer. Your audio was not sent anywhere else. You can change your language in /config.`
}

function wait(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) return reject(signal.reason)
    const onAbort = () => {
      clearTimeout(timer)
      reject(signal?.reason)
    }
    const timer = setTimeout(() => {
      signal?.removeEventListener('abort', onAbort)
      resolve()
    }, ms)
    signal?.addEventListener('abort', onAbort, { once: true })
  })
}

export async function transcribePcm(
  pcm: Buffer,
  language = speechLanguage(undefined),
  { onStatus, signal }: TranscribeOptions = {},
): Promise<string> {
  const wav = pcm16leToWav(pcm)
  const body = new FormData()
  body.append(
    'audio',
    new Blob([new Uint8Array(wav)], { type: 'audio/wav' }),
    'utterance.wav',
  )
  body.append('language', language)
  const deadline = Date.now() + DOWNLOAD_WAIT_LIMIT_MS
  let downloadingPack: string | undefined
  for (;;) {
    const timeout = AbortSignal.timeout(300_000)
    let response: Response
    try {
      response = await fetch(`${sidecarBaseUrl()}/v1/stt`, {
        method: 'POST',
        body,
        signal: signal ? AbortSignal.any([signal, timeout]) : timeout,
      })
    } catch (err) {
      throw new Error(
        `Local voice engine is not running (${String(err)}). Start Allternit Desktop or run services/voice.`,
      )
    }
    if (response.ok) {
      if (downloadingPack) onStatus?.(readyMessage(downloadingPack, language), 'ready')
      const json = (await response.json()) as { text?: string }
      return (json.text ?? '').trim()
    }
    const detail = await response.text().catch(() => '')
    let error: VoiceServiceError = {}
    try {
      error = (JSON.parse(detail) ?? {}) as VoiceServiceError
    } catch {
      // Not JSON; report the raw body below.
    }
    if (response.status === 503 && error.code === 'voice_pack_downloading') {
      if (Date.now() >= deadline) {
        throw new Error('Speech is still downloading. Try again in a few minutes.')
      }
      downloadingPack = error.pack
      onStatus?.(downloadMessage(error, language), 'downloading')
      await wait((error.retry_after_secs ?? 5) * 1000, signal)
      // The pack may be ready now; the next answer says so or reports progress.
      continue
    }
    const plain = response.status === 422 ? languageErrorMessage(error, language) : undefined
    if (plain) throw new Error(plain)
    throw new Error(`Local voice engine failed: HTTP ${response.status} ${detail}`.trim())
  }
}
