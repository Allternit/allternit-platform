import { randomUUID } from "node:crypto"
import { spawn } from "node:child_process"
import { open } from "node:fs/promises"
import { fail, raw, boundedBytes, interpret, id, InterpretFailure } from "./client"
import { checkRecordingAvailability, startRecording, stopRecording } from "@/runtime/services/voice"

const playbackError = (message: string) => new InterpretFailure({ code: "device-capability-required", message, requestId: randomUUID(), retryable: false })

export async function record(output: string, seconds: number): Promise<void> {
  if (!Number.isFinite(seconds) || seconds <= 0 || seconds > 30) fail("invalid-request", "Record between 1 and 30 seconds.")
  const available = await checkRecordingAvailability()
  if (!available.available) fail("device-capability-required", "Microphone capture unavailable. Check OS microphone permissions and the existing SoX/arecord voice dependencies, or supply a WAV file.")
  const chunks: Buffer[] = []
  let total = 0
  let timer: ReturnType<typeof setTimeout> | undefined
  let interrupted = false
  let finish!: () => void
  const ended = new Promise<void>((resolve) => { finish = resolve })
  const stop = () => { stopRecording(); finish() }
  const onSignal = () => { interrupted = true; stop() }
  process.once("SIGINT", onSignal)
  process.once("SIGTERM", onSignal)
  try {
    const started = await startRecording((chunk) => {
      total += chunk.length
      if (total > 16000 * 2 * seconds) { stop(); return }
      chunks.push(Buffer.from(chunk))
    }, finish, { silenceDetection: false })
    if (!started) fail("device-capability-required", "Recording could not start. Check microphone permission or supply an existing WAV file.")
    timer = setTimeout(stop, seconds * 1000)
    await ended
    if (interrupted) fail("device-capability-required", "Recording interrupted. No audio was uploaded.")
    const pcm = Buffer.concat(chunks)
    if (!pcm.length) fail("media-invalid", "No microphone samples were captured.")
    const wav = Buffer.alloc(44)
    wav.write("RIFF", 0); wav.writeUInt32LE(pcm.length + 36, 4); wav.write("WAVEfmt ", 8)
    wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22)
    wav.writeUInt32LE(16000, 24); wav.writeUInt32LE(32000, 28); wav.writeUInt16LE(2, 32); wav.writeUInt16LE(16, 34)
    wav.write("data", 36); wav.writeUInt32LE(pcm.length, 40)
    const file = await open(output, "wx", 0o600)
    try { await file.writeFile(Buffer.concat([wav, pcm])) } finally { await file.close() }
  } finally {
    if (timer) clearTimeout(timer)
    stopRecording()
    process.removeListener("SIGINT", onSignal); process.removeListener("SIGTERM", onSignal)
  }
}
export async function saveSpeech(sid: string, tid: string, output: string, play: boolean): Promise<void> {
  const turn = await interpret.getTurn(sid, tid)
  if (turn.result?.speech.state !== "ready") fail(turn.result?.speech.reason ?? "media-not-ready", "Speech is not ready. Text remains available through the turn command.")
  const response = await raw("GET", `${interpret.route(sid)}/turns/${id(tid)}/audio`)
  const mime = response.headers.get("content-type")?.split(";")[0]
  if (!["audio/mpeg", "audio/wav"].includes(mime ?? "")) fail("provider-protocol-error", "Speech endpoint returned an unsupported codec.")
  const bytes = await boundedBytes(response, 16 * 1024 * 1024)
  const file = await open(output, "wx", 0o600)
  try { await file.writeFile(bytes) } finally { await file.close() }
  if (play) await new Promise<void>((resolve, reject) => {
    const child = spawn(process.platform === "darwin" ? "afplay" : "ffplay", process.platform === "darwin" ? [output] : ["-nodisp", "-autoexit", "-loglevel", "quiet", output], { stdio: "ignore", windowsHide: true })
    const timer = setTimeout(() => { child.kill("SIGKILL"); reject(playbackError("Playback exceeded 180 seconds. The saved audio remains available.")) }, 180_000)
    const stop = () => { child.kill("SIGKILL") }
    process.once("SIGINT", stop); process.once("SIGTERM", stop)
    const cleanup = () => { clearTimeout(timer); process.removeListener("SIGINT", stop); process.removeListener("SIGTERM", stop) }
    child.once("error", () => { cleanup(); reject(playbackError("Audio saved. Playback needs afplay on macOS or ffplay on Linux/Windows.")) })
    child.once("exit", (code) => { cleanup(); code === 0 ? resolve() : reject(playbackError("Playback stopped. Saved audio remains available.")) })
  })
}
