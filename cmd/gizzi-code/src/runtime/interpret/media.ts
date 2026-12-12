import { spawnSync } from "node:child_process"
import { mkdtemp, open, writeFile, rm } from "node:fs/promises"
import { tmpdir } from "node:os"
import path from "node:path"
import { fail, id, interpret, request, LIMITS, type InterpretUploadTracking, type AddContext, type Language } from "./client"

function run(binary: string, args: string[]): string {
  const result = spawnSync(binary, args, { encoding: "utf8", timeout: 25_000, maxBuffer: 1024 * 1024, killSignal: "SIGKILL", windowsHide: true })
  if (result.error && (result.error as NodeJS.ErrnoException).code === "ENOENT")
    fail("media-not-ready", `${binary} is required for bounded media decoding. Install it separately, then retry.`)
  if (result.error || result.status !== 0) fail("media-invalid", "Media decoding failed or exceeded its time limit. Use a smaller supported local file.")
  return result.stdout
}
function probe(file: string) {
  const metadata = JSON.parse(run("ffprobe", ["-v", "error", "-protocol_whitelist", "file,pipe", "-show_streams", "-show_format", "-of", "json", file]))
  return metadata as { streams: Array<{ codec_type: string; width?: number; height?: number; sample_rate?: string; channels?: number; codec_name?: string }>; format: { duration?: string } }
}
function transcode(file: string, args: string[], output: string) {
  run("ffmpeg", ["-nostdin", "-v", "error", "-threads", "1", "-protocol_whitelist", "file,pipe", "-i", file, ...args, "-threads", "1", "-fs", String(LIMITS.imageBytes), "-y", output])
}
export async function localFile(file: string, max: number): Promise<Buffer> {
  const handle = await open(file, "r").catch(() => undefined)
  if (!handle) fail("media-invalid", "Select a readable nonempty regular local file.")
  try {
    const info = await handle.stat()
    if (!info.isFile() || info.size === 0) fail("media-invalid", "Select a nonempty regular local file.")
    if (info.size > max) fail("media-too-large", `Source exceeds the ${max}-byte limit. Select a smaller source.`)
    const bytes = Buffer.alloc(info.size + 1)
    let count = 0
    while (count < bytes.length) {
      const result = await handle.read(bytes, count, bytes.length - count, count)
      if (!result.bytesRead) break
      count += result.bytesRead
    }
    if (count > info.size) fail("media-invalid", "File changed during reading. Wait for it to finish writing, then retry.")
    return bytes.subarray(0, count)
  } finally { await handle.close() }
}
export async function upload(file: string, contentType: string, maximum: number, interpretUpload?: InterpretUploadTracking): Promise<string> {
  const bytes = await localFile(file, maximum)
  const body = { name: path.basename(file), contentType, bytes: bytes.length }
  const ticket = await request<{ fileId: string; putUrl: string }>("POST", "/files/uploads", body, { interpretUpload })
  const url = new URL(ticket.putUrl)
  if (url.protocol !== "https:" || url.username || url.password || !(url.hostname.endsWith(".r2.cloudflarestorage.com") || url.hostname === "api.allternit.com")) fail("provider-protocol-error", "Upload service returned an unsafe signed URL.")
  let response: Response
  try {
    response = await fetch(url, { method: "PUT", redirect: "error", headers: { "Content-Type": contentType }, body: new Uint8Array(bytes), signal: AbortSignal.timeout(90_000) })
  } catch { return fail("storage-unavailable", "Private upload failed. No turn was submitted.") }
  if (!response.ok) fail("storage-unavailable", "Private upload failed. No turn was submitted.")
  await request("POST", `/files/${ticket.fileId}/complete`, body)
  return ticket.fileId
}
function imageMime(bytes: Buffer): string | undefined {
  if (bytes.subarray(0, 3).equals(Buffer.from([255, 216, 255]))) return "image/jpeg"
  if (bytes.subarray(0, 8).equals(Buffer.from([137,80,78,71,13,10,26,10]))) return "image/png"
  if (bytes.toString("ascii",0,4) === "RIFF" && bytes.toString("ascii",8,12) === "WEBP") return "image/webp"
}
export async function prepareContext(sessionId: string, file: string, kind: "image" | "video" | "document" | "text", language: Language, frames = 12, limits: { [K in keyof typeof LIMITS]: number } = LIMITS): Promise<AddContext> {
  id(sessionId)
  const session = await interpret.session(sessionId)
  if (session.state !== "open") fail("invalid-request", "An open Interpret session is required before uploading media.")
  file = path.resolve(file)
  const bytes = await localFile(file, kind === "document" ? limits.documentBytes : kind === "text" ? limits.textChars : kind === "image" ? limits.imageBytes : limits.videoBytes)
  if (kind === "document" || kind === "text") {
    if (kind === "document" && bytes.toString("ascii", 0, 5) !== "%PDF-") fail("media-invalid", "Choose a PDF document.")
    if (kind === "text") { try { new TextDecoder("utf-8", { fatal: true }).decode(bytes) } catch { fail("media-invalid", "Choose UTF-8 text.") } }
    return { kind, fileId: await upload(file, kind === "document" ? "application/pdf" : "text/plain", kind === "document" ? limits.documentBytes : limits.textChars) }
  }
  if (kind === "image" && !imageMime(bytes)) fail("media-invalid", "Images must be JPEG, PNG or WebP with valid magic bytes.")
  if (kind === "video" && !(bytes.toString("ascii",4,8) === "ftyp" || bytes.subarray(0,4).equals(Buffer.from([26,69,223,163]))))
    fail("media-invalid", "Videos must be MP4 or WebM.")
  const dir = await mkdtemp(path.join(tmpdir(), "gizzi-interpret-"))
  try {
    // Decode a bounded private snapshot, not a path another process can grow or replace.
    file = path.join(dir, kind === "image" ? "source-image" : bytes.toString("ascii",4,8) === "ftyp" ? "source.mp4" : "source.webm")
    await writeFile(file, bytes, { mode: 0o600, flag: "wx" })
    const metadata = probe(file)
    const video = metadata.streams.find((stream) => stream.codec_type === "video")
    if (!video?.width || !video.height || video.width * video.height > 40_000_000) fail("media-invalid", "Image dimensions are invalid or exceed the decode budget.")
    const scale = `scale=w='min(${limits.imageLongEdgePx},iw)':h='min(${limits.imageLongEdgePx},ih)':force_original_aspect_ratio=decrease`
    if (kind === "image") {
      const output = path.join(dir, "image.jpg")
      transcode(file, ["-vf", scale, "-frames:v", "1", "-q:v", "3"], output)
      return { kind, fileId: await upload(output, "image/jpeg", limits.imageBytes) }
    }
    const durationMs = Math.ceil(Number(metadata.format.duration) * 1000)
    if (!Number.isSafeInteger(durationMs) || durationMs <= 0 || durationMs > limits.videoDurationMs)
      fail("media-too-large", "Video exceeds the permitted duration or has no reliable duration. Trim it first.")
    if (!Number.isInteger(frames) || frames < 2 || frames > LIMITS.framesPerVideo) fail("invalid-request", "Use between 2 and 24 sampled frames.")
    // Apply the account-specific server cap before choosing timestamps or decoding frames.
    const count = Math.min(frames, limits.framesPerVideo)
    if (!Number.isInteger(count) || count < 2) fail("invalid-request", "Use between 2 and 24 sampled frames.")
    const sampled: Array<{ fileId: string; atMs: number }> = []
    for (let i = 0; i < count; i++) {
      const atMs = Math.round(i * Math.max(0, durationMs - 100) / (count - 1))
      const output = path.join(dir, `frame-${i}.jpg`)
      transcode(file, ["-ss", String(atMs / 1000), "-vf", scale, "-frames:v", "1", "-q:v", "3"], output)
      sampled.push({ fileId: await upload(output, "image/jpeg", limits.imageBytes, { sessionId, role: "derivative" }), atMs })
    }
    let audio: Extract<AddContext, { kind: "video" }>["audio"] = { state: "absent" }
    if (metadata.streams.some((stream) => stream.codec_type === "audio")) {
      const output = path.join(dir, "audio.wav")
      // Existing audio must decode successfully: never silently drop a failed audio track.
      transcode(file, ["-vn", "-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le", "-t", String(durationMs / 1000)], output)
      audio = { state: "present", fileId: await upload(output, "audio/wav", 8 * 1024 * 1024, { sessionId, role: "derivative" }), startMs: 0, durationMs, language }
    }
    return { kind, fileId: await upload(file, bytes.toString("ascii",4,8) === "ftyp" ? "video/mp4" : "video/webm", limits.videoBytes), durationMs, frames: sampled, audio }
  } finally { await rm(dir, { recursive: true, force: true }) }
}
export async function audioInput(sessionId: string, file: string, language: Language, limits: { [K in keyof typeof LIMITS]: number } = LIMITS) {
  id(sessionId)
  const session = await interpret.session(sessionId)
  if (session.state !== "open") fail("invalid-request", "An open Interpret session is required before uploading media.")
  file = path.resolve(file)
  const bytes = await localFile(file, limits.audioBytes)
  if (bytes.toString("ascii",0,4) !== "RIFF" || bytes.toString("ascii",8,12) !== "WAVE") fail("media-invalid", "Audio input must be a 16 kHz mono PCM16 WAV file.")
  const dir = await mkdtemp(path.join(tmpdir(), "gizzi-interpret-"))
  try {
    file = path.join(dir, "utterance.wav")
    await writeFile(file, bytes, { mode: 0o600, flag: "wx" })
    const metadata = probe(file)
    const stream = metadata.streams.find((value) => value.codec_type === "audio")
    const durationMs = Math.ceil(Number(metadata.format.duration) * 1000)
    if (stream?.codec_name !== "pcm_s16le" || stream?.sample_rate !== "16000" || stream.channels !== 1 || !Number.isSafeInteger(durationMs) || durationMs <= 0 || durationMs > limits.utteranceMs)
      fail("media-invalid", "Supply a 16 kHz mono PCM16 WAV utterance of at most 30 seconds.")
    return { kind: "audio" as const, fileId: await upload(file, "audio/wav", limits.audioBytes, { sessionId, role: "capture" }), language, durationMs }
  } finally { await rm(dir, { recursive: true, force: true }) }
}
