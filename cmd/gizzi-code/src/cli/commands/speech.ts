import { cmd } from './cmd'
import { InterpretCommand } from './interpret'
import { SPEECH } from '@/runtime/speech/catalog'
import { readFile, stat, writeFile } from 'node:fs/promises'
import { sidecarBaseUrl, speechLanguage, transcribePcm } from '@/cli/ui/ink-app/services/localVoiceSTT'
import { getInitialSettings } from '@/cli/ui/ink-app/utils/settings/settings'

/** One Speech command group. Existing `interpret` remains a compatibility entry. */
export const SpeechCommand = cmd({
  command: 'speech',
  describe: 'Speech: dictation, conversation, translation and read-aloud',
  builder: (yargs) => yargs
    .command({
      command: 'cache-report <sessionID>',
      describe: 'Compare recorded cache tokens for spoken and text turns in this project',
      builder: (args) => args.positional('sessionID', { type: 'string', demandOption: true }),
      handler: async (args) => {
        const { bootstrap } = await import('@/cli/bootstrap')
        await bootstrap(process.cwd(), async () => {
          const { Instance } = await import('@/runtime/context/project/instance')
          const { Session } = await import('@/runtime/session')
          const { speechCacheReport } = await import('@/runtime/speech/cache-report')
          const sessionID = String(args.sessionID)
          const session = await Session.get(sessionID)
          if (session.projectID !== Instance.project.id) throw new Error('Open this session in its own project.')
          const messages = await Session.messages({ sessionID })
          const report = speechCacheReport(messages.map(({ info }) => info))
          process.stdout.write(JSON.stringify(report, null, 2) + '\n')
        })
      },
    })
    .command({
      command: 'catalog',
      describe: 'Show Speech adapters and modes (catalogue, not live readiness)',
      handler: () => { process.stdout.write(JSON.stringify(SPEECH, null, 2) + '\n') },
    })
    .command({ ...InterpretCommand, command: 'translation <action> [session]' })
    .command({
      command: 'dictate <file>',
      describe: 'Transcribe a WAV file through local Speech',
      builder: (args) => args.positional('file', { type: 'string', demandOption: true }),
      handler: async (args) => {
        const file = String(args.file)
        if ((await stat(file)).size > 32 * 1024 * 1024) throw new Error('Speech input exceeds 32 MiB.')
        const audio = await readFile(file)
        if (audio.toString('ascii', 0, 4) !== 'RIFF' || audio.toString('ascii', 8, 12) !== 'WAVE') {
          throw new Error('Supply a WAV recording. Compressed audio must be decoded first.')
        }
        const text = await transcribePcm(audio, speechLanguage(getInitialSettings().language), {
          onStatus: (message) => { process.stderr.write(message + '\n') },
        })
        process.stdout.write(text + '\n')
      },
    })
    .command({
      command: 'read-aloud',
      describe: 'Render text to WAV with local Speech (no microphone)',
      builder: (args) => args
        .option('text', { type: 'string', demandOption: true })
        .option('out', { type: 'string', demandOption: true, describe: 'New WAV file; existing files are not overwritten' }),
      handler: async (args) => {
        const text = String(args.text)
        if (!text.trim() || text.length > 8000) throw new Error('Supply 1–8,000 characters.')
        const response = await fetch(`${sidecarBaseUrl()}/v1/tts`, {
          method: 'POST', headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ text, format: 'wav' }), signal: AbortSignal.timeout(300_000),
        })
        if (!response.ok) throw new Error(`Speech synthesis failed: HTTP ${response.status}`)
        const reader = response.body?.getReader()
        if (!reader) throw new Error('Speech returned no audio.')
        const chunks: Uint8Array[] = []
        let size = 0
        try {
          for (;;) {
            const next = await reader.read()
            if (next.done) break
            size += next.value.length
            if (size > 64 * 1024 * 1024) throw new Error('Speech output exceeds 64 MiB.')
            chunks.push(next.value)
          }
        } finally { await reader.cancel().catch(() => {}) }
        const audio = Buffer.concat(chunks)
        if (audio.toString('ascii', 0, 4) !== 'RIFF' || audio.toString('ascii', 8, 12) !== 'WAVE') {
          throw new Error('Speech returned invalid WAV audio.')
        }
        await writeFile(String(args.out), audio, { flag: 'wx' })
        process.stdout.write(String(args.out) + '\n')
      },
    })
    .demandCommand(1),
  handler: () => {},
})
