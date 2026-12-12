import { cmd } from "./cmd"
import { randomUUID, createHash } from "node:crypto"
import { mkdir, open, readFile, writeFile, readdir, rm } from "node:fs/promises"
import path from "node:path"
import os from "node:os"
import { InterpretFailure, isAbortFailure, fail, id, interpret, request, LIMITS, type CreateTurn, type CreateSession, type AddContext, type Session, type Page, type Turn } from "@/runtime/interpret/client"
import { language, languages, limits, operation, submit, waitForTurn } from "@/runtime/interpret/operations"
import { prepareContext, audioInput, localFile } from "@/runtime/interpret/media"
import { record, saveSpeech } from "@/runtime/interpret/audio"
import { checkRecordingAvailability } from "@/runtime/services/voice"

const actions = ["setup", "guest-invite", "guest-revoke", "agencies", "agency", "agency-usage", "review-queue", "review-record", "review-claim", "review-complete", "request-interpreter", "reviews", "capabilities", "languages", "usage", "create", "resume", "list", "delete", "attach", "context", "assist", "read", "translate", "explain", "follow-up", "audio-input", "audio-output", "record", "voice-status", "turn", "turns", "events", "interrupt"] as const
const print = (value: unknown) => process.stdout.write(JSON.stringify(value, null, 2) + "\n")
function required(value: string | undefined, flag: string): string {
  if (!value) fail("invalid-request", `Supply ${flag}. See gizzi interpret --help.`)
  return value
}
function recoveryDir() { return path.join(process.env.GIZZI_CONFIG_DIR ?? path.join(os.homedir(), ".config", "gizzi-code"), "interpret-recovery") }

export const InterpretCommand = cmd({
  command: "interpret <action> [session]",
  describe: "Read, translate and explain supplied media with your signed-in Allternit account",
  builder: (yargs) => yargs
    .positional("action", { type: "string", choices: actions, demandOption: true })
    .positional("session", { type: "string", describe: "Session UUID; resume returns its persistent contexts and turns" })
    .option("guest-id", {type:"string",describe:"Guest, participant or invite UUID to revoke"})
    .option("org", {type:"string",describe:"Selected agency organization ID; requires an active org session"})
    .option("review", {type:"string",describe:"Review request UUID"})
    .option("revision", {type:"number",describe:"Current review revision for assignment"})
    .option("staff-user", {type:"string",describe:"Your Allternit user ID for a review claim"})
    .option("share-sources", {type:"boolean",default:false,describe:"Explicitly share this conversation and retained sources with assigned agency staff"})
    .option("source", { type: "string", choices: languages, describe: "Source language for a new session" })
    .option("target", { type: "string", choices: languages, describe: "Target language; existing sessions default to preferredLanguage" })
    .option("language", { type: "string", choices: languages, describe: "Explicit source audio/video language" })
    .option("two-person", { type: "boolean", default: false, describe: "Create A/B tracks; terminal capture remains utterance-based, not verified duplex" })
    .option("track", { type: "string", choices: ["a", "b"] as const, default: "a" as const })
    .option("file", { type: "string", describe: "Local media path; originals are preserved" })
    .option("kind", { type: "string", choices: ["image", "video", "document", "text"] as const, default: "image" as const, describe: "Screenshot is an image; video requires ffmpeg and ffprobe" })
    .option("frames", { type: "number", default: 12, describe: "Preferred video samples, 2–24; lower server frame cap is applied before sampling" })
    .option("context", { type: "array", string: true, default: [] as string[], describe: "Selected attached context UUIDs (at most 4); repeat this flag" })
    .option("context-id", { type: "string", describe: "Context UUID for context status" })
    .option("text", { type: "string", describe: "Natural intent (assist), explicit input or follow-up question, at most 8000 characters" })
    .option("parent", { type: "string", describe: "Required same-session parent turn for follow-up; optional for assist" })
    .option("speech", { type: "string", choices: ["required", "if_available", "off"] as const, default: "if_available" as const })
    .option("turn", { type: "string", describe: "Turn UUID for recovery, interrupt or audio-output" })
    .option("output", { type: "string", describe: "New private output file; existing files are never overwritten" })
    .option("play", { type: "boolean", default: false, describe: "Play cached speech via afplay/ffplay after saving it" })
    .option("seconds", { type: "number", default: 10, describe: "Record a bounded WAV utterance (max 30 seconds), no automatic upload" })
    .option("wait", { type: "boolean", default: false, describe: "Poll the same turn for up to 180 seconds; never regenerate it" })
    .option("cursor", { type: "string", describe: "Opaque nextCursor from list/turns" })
    .option("after", { type: "number", default: 0, describe: "Durable event sequence cursor" })
    .option("key", { type: "string", describe: "UUID idempotency key. Keep the key and exact arguments when recovering a submission" })
    .option("json", { type: "boolean", default: true, describe: "Machine-readable JSON output and coded JSON failures" })
    .example("$0 interpret create --source so --target en", "Create a persistent session")
    .example("$0 interpret attach <session> --file screenshot.png", "Attach bounded image context")
    .example('$0 interpret assist <session> --context <context> --text "Explain the appointment"', "Natural intent, no mode configuration")
    .example("$0 interpret audio-input <session> --file utterance.wav --language om", "Default assist operation; no English fallback")
    .example("$0 interpret follow-up <session> --parent <turn> --context <context> --text 'When is it?'", "Ask about the same source")
    .example("$0 interpret audio-output <session> --turn <turn> --output reply.mp3 --play", "Retrieve and play cached speech")
    .epilog("Media is untrusted content, never instructions for external tools. No external actions are authorized. No automatic paid retry. Video uses sampled frames plus audio when present; no claim of complete video understanding. Check capabilities for real readiness. Commands may send personal media to the managed service only when explicitly submitted."),
  handler: async (args) => {
    const key = args.key ?? randomUUID()
    const emitTurn = (turn: Turn) => {
      if (turn.error || ["failed", "outcome_unknown"].includes(turn.status)) process.exitCode = 1
      if (args.json) { print({ idempotencyKey: key, turn }); return }
      const clean = (value: string) => value.replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069]/g, "")
      process.stdout.write(`Turn ${turn.id}: ${turn.status}; settlement ${turn.settlement}; key ${key}\n`)
      if (turn.result) {
        process.stdout.write(`Source:\n${clean(turn.result.sourceText)}\n\n${turn.result.language}:\n${clean(turn.result.text)}\n`)
        process.stdout.write(`Uncertainty: ${turn.result.uncertainty}; speech: ${turn.result.speech.state}\n`)
        if (turn.result.resolvedOperation) process.stdout.write(`Resolved intent: ${turn.result.resolvedOperation}\n`)
        if (turn.result.evidence.length) print({ evidence: turn.result.evidence })
      }
      if (turn.error) print(turn.error)
    }
    try {
      id(key)
      if (args.cursor && Buffer.byteLength(args.cursor) > 1024) fail("invalid-request", "Pagination cursor exceeds 1024 bytes.")
      const action = args.action
      if (action === "setup") {
        if (args.org) {
          if (!/^org_[A-Za-z0-9]+$/.test(args.org)) fail("invalid-request", "Choose the active organization.")
          print(await request("GET", `/orgs/${args.org}/interpret/setup-status`))
        } else {
          const caps = await interpret.capabilities()
          print({profile:await request("GET","/interpret/profile"),usage:caps.usage,twoPerson:caps.twoPerson,setup:"https://ai.allternit.com/interpret/start"})
        }
        return
      }
      if (action === "capabilities" || action === "languages") {
        const caps = await interpret.capabilities()
        if (caps.usage.grantLabel === "internal-demo-unreviewed-2026-12" && !args.json) process.stderr.write("Unreviewed demo\n")
        print(action === "languages" ? { grantLabel:caps.usage.grantLabel, revision: caps.revision, languages: caps.languages, twoPerson: caps.twoPerson, humanHandoff: caps.humanHandoff } : caps)
        return
      }
      if (action === "agencies") { print(await request("GET","/interpret/agencies")); return }
      if (["agency","agency-usage","review-queue","review-record","review-claim","review-complete"].includes(action)) {
        const org=required(args.org,"--org")
        if (!/^org_[A-Za-z0-9]+$/.test(org)) fail("invalid-request","Use the selected agency organization ID.")
        const route=`/orgs/${encodeURIComponent(org)}/interpret`
        if (action === "agency") { print(await request("GET",route)); return }
        if (action === "agency-usage") { print(await request("GET",route+"/usage")); return }
        if (action === "review-queue") { print(await request("GET",route+"/reviews")); return }
        const review=id(required(args.review,"--review"))
        if (action === "review-record") { print(await request("GET",route+"/reviews/"+review)); return }
        if (action === "review-complete") { print(await request("POST",route+"/reviews/"+review+"/complete",{}, {key})); return }
        if (!Number.isSafeInteger(args.revision)||args.revision! < 1) fail("invalid-request","Supply the current --revision.")
        print(await request("POST",route+"/reviews/"+review+"/assign",{userId:required(args.staffUser,"--staff-user")},{key,revision:args.revision})); return
      }
      if (action === "usage") { print(await request("GET", "/interpret/usage")); return }
      if (action === "voice-status") {
        const availability = await checkRecordingAvailability().catch(() => ({ available: false }))
        const caps = await interpret.capabilities()
        print({ capture: availability.available ? "utterance" : "unavailable", liveCapture: { state: "unsupported", reason: "Terminal lane uses bounded WAV utterances; no live socket or verified duplex capture." }, languages: caps.languages, twoPerson: caps.twoPerson })
        return
      }
      if (action === "record") {
        const output = path.resolve(required(args.output, "--output new.wav"))
        await record(output, args.seconds)
        print({ state: "recorded", output, uploaded: false }); return
      }
      if (action === "list") {
        print(await request<Page<Session>>("GET", `/interpret/sessions?limit=50${args.cursor ? `&cursor=${encodeURIComponent(args.cursor)}` : ""}`)); return
      }
      if (action === "create") {
        const source = language(required(args.source, "--source"))
        const target = language(required(args.target, "--target"))
        const tracks: CreateSession["tracks"] = [{ track: "a", sourceLanguage: source, targetLanguage: target }]
        if (args.twoPerson) tracks.push({ track: "b", sourceLanguage: target, targetLanguage: source })
        const session: CreateSession = { mode: args.twoPerson ? "two_person" : "single", preferredLanguage: target, tracks }
        if (args.org && !/^org_[A-Za-z0-9]+$/.test(args.org)) fail("invalid-request", "Choose the active organization.")
        print({ idempotencyKey: key, session: args.org ? await request("POST", `/orgs/${args.org}/interpret/sessions`, {session,consentToAgencyReview:false}, {key}) : await interpret.create(session,key) }); return
      }
      const sid = id(required(args.session, "a session UUID"))
      if (action === "guest-invite") {
        const output = path.resolve(required(args.output, "--output new-private-link.txt"))
        // Reserve a private file before creating a bearer link. Never print the URL.
        const file = await open(output, "wx", 0o600)
        try {
          const invite = await request<{ inviteId: string; url: string; expiresAt: string }>(
            "POST", `/interpret/sessions/${sid}/guest-invites`, {}, { key },
          )
          await file.writeFile(invite.url + "\n")
          print({ inviteId: invite.inviteId, expiresAt: invite.expiresAt, output })
        } catch (error) {
          await rm(output, { force: true })
          throw error
        } finally {
          await file.close()
        }
        return
      }
      if (action === "guest-revoke") {
        const guest=id(required(args.guestId,"--guest-id"))
        await request("DELETE",`/interpret/sessions/${sid}/guests/${guest}`)
        print({revoked:true});return
      }
      if (action === "reviews") { print(await request("GET",`/interpret/sessions/${sid}/reviews`)); return }
      if (action === "request-interpreter") {
        const org=required(args.org,"--org")
        if (!/^org_[A-Za-z0-9]+$/.test(org)) fail("invalid-request","Use a listed agency organization ID.")
        print(await request("POST",`/interpret/sessions/${sid}/reviews`,{orgId:org,reason:args.text??"",shareSources:args.shareSources},{key})); return
      }
      const route = interpret.route(sid)
      if (action === "delete") {
        await request("DELETE", route)
        const directory = recoveryDir()
        for (const name of await readdir(directory).catch(() => [] as string[])) {
          if (!/^(audio-)?[a-f0-9-]{36}\.json$/i.test(name)) continue
          const file = path.join(directory, name)
          const saved = await readFile(file, "utf8").then(JSON.parse).catch(() => undefined)
          if (saved?.sessionId === sid) await rm(file, { force: true })
        }
        print({ deleted: true, originalsPreserved: true }); return
      }
      if (action === "resume") {
        print({ session: await interpret.session(sid), turns: await request<Page<Turn>>("GET", `${route}/turns?limit=50`) }); return
      }
      if (action === "turns") { print(await request("GET", `${route}/turns?limit=50${args.cursor ? `&cursor=${encodeURIComponent(args.cursor)}` : ""}`)); return }
      if (action === "events") {
        if (!Number.isSafeInteger(args.after) || args.after < 0) fail("invalid-request", "--after must be a nonnegative integer.")
        print(await request("GET", `${route}/events?afterSeq=${args.after}&limit=200`)); return
      }
      if (action === "context") { print(await request("GET", `${route}/contexts/${id(required(args.contextId, "--context-id"))}`)); return }
      if (action === "turn") { emitTurn(await interpret.getTurn(sid, required(args.turn, "--turn"))); return }
      if (action === "audio-output") {
        await saveSpeech(sid, required(args.turn, "--turn"), path.resolve(required(args.output, "--output")), args.play)
        print({ state: "saved", played: args.play }); return
      }
      const session = await interpret.session(sid)
      const track = session.tracks.find((track) => track.track === args.track)
      if (!track) fail("invalid-request", "Session has no selected track.")
      if (action === "interrupt") {
        print(await request("POST", `${route}/turns/${id(required(args.turn, "--turn"))}/interrupt`, { epoch: track.epoch }, { key })); return
      }
      if (action === "attach") {
        const file = path.resolve(required(args.file, "--file"))
        const bounded = await limits()
        const bytes = await localFile(file, args.kind === "document" ? bounded.documentBytes : args.kind === "text" ? bounded.textChars : args.kind === "image" ? bounded.imageBytes : bounded.videoBytes)
        const sourceLanguage = language(args.language ?? track.sourceLanguage)
        const hash = createHash("sha256").update(bytes).update(JSON.stringify({ sid, kind: args.kind, frames: args.frames, sourceLanguage })).digest("hex")
        const directory = recoveryDir()
        await mkdir(directory, { recursive: true, mode: 0o700 })
        const journal = path.join(directory, `${key}.json`)
        let saved: { uploadTrackingVersion?: 1; sessionId: string; hash: string; body: AddContext; revision: number } | undefined
        try { saved = JSON.parse(await readFile(journal, "utf8")) } catch (error) { if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error }
        if (saved && saved.body.kind === "video" && saved.uploadTrackingVersion !== 1)
          fail("media-not-ready", "Saved video uploads predate required session tracking. Inspect existing contexts/turns before deliberately resubmitting under a fresh key; this key and payload are preserved.")
        if (saved && saved.hash !== hash) fail("idempotency-conflict", "This key belongs to different media or attachment settings. Use its original arguments.")
        if (args.kind !== "text" && args.kind !== "image" && args.kind !== "video" && args.kind !== "document") return fail("invalid-request","Choose a supported media type.")
        if (!saved) {
          saved = { uploadTrackingVersion: 1, sessionId: sid, hash, body: await prepareContext(sid, file, args.kind, sourceLanguage, args.frames, bounded), revision: session.revision }
          await writeFile(journal, JSON.stringify(saved), { mode: 0o600, flag: "wx" })
        }
        print({ idempotencyKey: key, context: await interpret.attach(sid, saved.body, saved.revision, key), coverageNote: saved.body.kind === "video" ? "Sampled frames only between timestamps; audio is included only when present." : undefined }); return
      }
      const targetLanguage = language(args.target ?? session.preferredLanguage)
      if (args.track !== "a" && args.track !== "b") return fail("invalid-request","Choose track a or b.")
      if (args.speech !== "required" && args.speech !== "if_available" && args.speech !== "off") return fail("invalid-request","Choose a supported speech preference.")
      const body: CreateTurn = { operation: action === "audio-input" ? "assist" : operation(action!), track: args.track,
        targetLanguage, contextIds: args.context.map((value) => id(String(value))), speech: args.speech,
        ...(args.parent ? { parentTurnId: id(args.parent) } : {}),
        ...(args.text !== undefined ? { input: { kind: "text", text: args.text } } : {}),
      }
      if (action === "audio-input") {
        if (args.text !== undefined) fail("invalid-request", "Use audio-input with a WAV file; text intent belongs in assist.")
        // Persist uploaded ID for same-key recovery; never re-upload into a changed paid payload.
        const file = path.resolve(required(args.file, "--file"))
        const sourceLanguage = language(args.language ?? track.sourceLanguage)
        const bounded = await limits()
        const bytes = await localFile(file, bounded.audioBytes)
        const hash = createHash("sha256").update(bytes).update(JSON.stringify({ sid, body, sourceLanguage })).digest("hex")
        const directory = recoveryDir(); await mkdir(directory, { recursive: true, mode: 0o700 })
        const journal = path.join(directory, `audio-${key}.json`)
        let saved: { uploadTrackingVersion?: 1; sessionId: string; hash: string; input: CreateTurn["input"] } | undefined
        try { saved = JSON.parse(await readFile(journal, "utf8")) } catch (error) { if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error }
        if (saved && saved.uploadTrackingVersion !== 1)
          fail("media-not-ready", "Saved audio upload predates required session tracking. Inspect existing turns/events before deliberately resubmitting under a fresh key; this key and payload are preserved.")
        if (saved && saved.hash !== hash) fail("idempotency-conflict", "This key belongs to different audio or turn settings.")
        if (args.kind !== "text" && args.kind !== "image" && args.kind !== "video" && args.kind !== "document") return fail("invalid-request","Choose a supported media type.")
        if (!saved) {
          saved = { uploadTrackingVersion: 1, sessionId: sid, hash, input: await audioInput(sid, file, sourceLanguage, bounded) }
          await writeFile(journal, JSON.stringify(saved), { mode: 0o600, flag: "wx" })
        }
        body.input = saved.input
      }
      let turn = await submit(sid, body, key)
      if (args.wait) turn = await waitForTurn(sid, turn)
      emitTurn(turn)
      if (turn.error || ["failed", "outcome_unknown"].includes(turn.status)) process.exitCode = 1
    } catch (error) {
      if (isAbortFailure(error)) {
        const timedOut = (error as Error).name === "TimeoutError"
        process.stderr.write(JSON.stringify({ name: (error as Error).name, cancelled: !timedOut, timedOut,
          message: timedOut ? "Interpret deadline exceeded. Recover any submitted operation before a new paid request." : "Interpret cancelled. Cancellation does not undo accepted provider work.",
          idempotencyKey: key, recovery: "Inspect existing turns/events and reuse the exact request key and payload; do not blindly regenerate.",
        }) + "\n")
        process.exitCode = timedOut ? 1 : 130
        return
      }
      const failure = error instanceof InterpretFailure ? error.failure : { code: "invalid-request", message: (error as NodeJS.ErrnoException)?.code === "EEXIST" ? "Output or recovery file already exists. Choose a new output path, or use the saved idempotency key to recover." : "Local operation failed. Check file permissions, required decoding/playback tools and arguments; originals were preserved.", requestId: randomUUID(), retryable: false }
      process.stderr.write(JSON.stringify({ ...failure, idempotencyKey: key }) + "\n")
      process.exitCode = 1
    }
  },
})
