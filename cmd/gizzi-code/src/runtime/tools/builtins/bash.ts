import { GuidanceShell } from "@/runtime/session/guidance-shell"
import { GuidanceContext } from "@/runtime/session/guidance-context"
import z from "zod/v4"
import { LabelField } from "@/runtime/primitives/gap-types"
import { spawn } from "child_process"
import { Tool } from "@/runtime/tools/builtins/tool"
import path from "path"
import os from "os"
import DESCRIPTION from "@/runtime/tools/builtins/bash.txt"
import { Log } from "@/shared/util/log"
import { Instance } from "@/runtime/context/project/instance"
import { lazy } from "@/shared/util/lazy"
import { Language } from "web-tree-sitter"

import { $ } from "bun"
import { Filesystem } from "@/shared/util/filesystem"
import { fileURLToPath } from "url"
import { Flag } from "@/runtime/context/flag/flag.ts"
import { Shell } from "@/runtime/integrations/shell/shell"
import { ProcessRegistry } from "@/runtime/process-registry"

import { BashArity } from "@/runtime/tools/guard/permission/arity"
import { Catastrophic } from "@/runtime/tools/guard/permission/catastrophic"
import { PermissionNext } from "@/runtime/tools/guard/permission/next"
import { ShellEnv } from "@/runtime/integrations/shell/env"
import { SecretRedactor } from "@/shared/util/secret-redactor"
import { Config } from "@/runtime/context/config/config"
import { Truncate } from "@/runtime/tools/builtins/truncation"
import { Plugin } from "@/runtime/integrations/plugin"
import { SessionSandbox } from "@/runtime/context/sandbox/session-sandbox"
import { Sandbox } from "@/runtime/integrations/shell/sandbox"
import { VmSession } from "@/runtime/context/vm/vm-session"
import { AsyncCalls } from "@/runtime/session/async/calls"
import { BackgroundTask } from "@/runtime/session/background-task"
import { Identifier } from "@/shared/id/id"
import { EnvironmentRuntime } from "@/runtime/session/environment/runtime-state"
import { BotToolSecrets } from "@/runtime/session/bot-tool-secrets"
import { FolderGrants } from "@/runtime/tools/builtins/external-directory"
import fs, { type Stats } from "fs"

const MAX_METADATA_LENGTH = 30_000
const DEFAULT_TIMEOUT = Flag.GIZZI_EXPERIMENTAL_BASH_DEFAULT_TIMEOUT_MS || 2 * 60 * 1000

export const log = Log.create({ service: "bash-tool" })

type BashMetadata = {
  output: string
  description: string
  exit?: number | null
  vm_backed?: boolean
  background?: boolean
  backgroundTaskID?: string
}
type BashResult = { title: string; metadata: BashMetadata; output: string; attachments?: ReturnType<typeof GuidanceShell.takeAttachments> }

const resolveWasm = (asset: string) => {
  if (asset.startsWith("file://")) return fileURLToPath(asset)
  if (asset.startsWith("/") || /^[a-z]:/i.test(asset)) return asset
  const url = new URL(asset, import.meta.url)
  return fileURLToPath(url)
}

// From source a .wasm import is a path or file:// URL. The compiled binary
// embeds it as bytes (wasm-embed plugin in script/build-production.js), so
// treat both. Treating only the string form made every bash call in a compiled
// gizzi fail with "asset.startsWith is not a function".
type WasmAsset = string | Uint8Array

const parser = lazy(async () => {
  const { Parser } = await import("web-tree-sitter")
  const { default: treeWasm } = (await import("web-tree-sitter/tree-sitter.wasm" as string, {
    with: { type: "wasm" },
  })) as { default: WasmAsset }
  if (typeof treeWasm === "string") {
    const treePath = resolveWasm(treeWasm)
    await Parser.init({
      locateFile() {
        return treePath
      },
    })
  } else {
    await Parser.init({ wasmBinary: treeWasm } as Parameters<typeof Parser.init>[0])
  }
  const { default: bashWasm } = (await import("tree-sitter-bash/tree-sitter-bash.wasm" as string, {
    with: { type: "wasm" },
  })) as { default: WasmAsset }
  const bashLanguage = await Language.load(typeof bashWasm === "string" ? resolveWasm(bashWasm) : bashWasm)
  const p = new Parser()
  p.setLanguage(bashLanguage)
  return p
})

// Tool is named "bash" for LLM compatibility (models are trained on this name).
// The actual shell used is determined by Shell.acceptable() and may be zsh, fish, etc.
export const BashTool = Tool.define("bash", async () => {
  const shell = Shell.acceptable()
  log.info("bash tool using shell", { shell })

  return {
    description: DESCRIPTION.replaceAll("${directory}", Instance.workdir)
      .replaceAll("${maxLines}", String(Truncate.MAX_LINES))
      .replaceAll("${maxBytes}", String(Truncate.MAX_BYTES)),
    parameters: z.object({
      ...LabelField,
      command: z.string().describe("The command to execute"),
      timeout: z.number().describe("Optional timeout in milliseconds").optional(),
      workdir: z
        .string()
        .describe(
          `The working directory to run the command in. Defaults to ${Instance.workdir}. Use this instead of 'cd' commands.`,
        )
        .optional(),
      description: z
        .string()
        .describe(
          "Clear, concise description of what this command does in 5-10 words. Examples:\nInput: ls\nOutput: Lists files in current directory\n\nInput: git status\nOutput: Shows working tree status\n\nInput: npm install\nOutput: Installs package dependencies\n\nInput: mkdir foo\nOutput: Creates directory 'foo'",
        ),
      run_in_background: z
        .boolean()
        .describe(
          "Run the command as a durable background task and return immediately with its task id. Use task_output to read its output and task_stop to stop it.",
        )
        .optional(),
    }),
    async execute(params, ctx): Promise<BashResult> {
      // AllternitOS step 10: no secret value reaches model context. Everything this tool returns
      // (stdout + stderr, VM and local, foreground and background) passes the secret redactor:
      // the values of credential-named variables the command got, plus credential shapes.
      let redactor = new SecretRedactor()
      const result = await (async (): Promise<BashResult> => {
      const cwd = params.workdir || Instance.workdir
      if (params.timeout !== undefined && params.timeout < 0) {
        throw new Error(`Invalid timeout value: ${params.timeout}. Timeout must be a positive number.`)
      }
      ctx.abort.throwIfAborted()
      const remaining = typeof ctx.extra?.remainingMs === "function" ? ctx.extra.remainingMs() : Infinity
      const timeout = ctx.extra?.guidanceCapabilityToken ? boundedCommandTimeout(params.timeout, remaining) : params.timeout ?? DEFAULT_TIMEOUT
      const tree = await parser().then((p) => p.parse(params.command))
      if (!tree) {
        throw new Error("Failed to parse command")
      }
      // Hard floor over the whole command line (per-command patterns are also
      // checked in evaluatePolicy). Catches what spans tree-sitter `command`
      // nodes — a fork bomb's function body — and treats a tree-sitter parse
      // error on a command naming a guarded program as a denial.
      const floor = Catastrophic.check(params.command, { parseError: tree.rootNode.hasError })
      if (floor) throw new PermissionNext.FloorError(floor.reason, params.command)
      // A command that reads a bot key this turn doesn't have must not run half-working. This comes
      // before the permission asks: nobody should approve a command that won't run.
      const noKey = await BotToolSecrets.refuse(ctx.sessionID, params.command, ctx.abort)
      if (noKey) {
        return { title: params.description, metadata: { output: noKey, description: params.description }, output: noKey }
      }
      const directories = new Set<string>()
      // Lean: the model's own editable context is not an outside folder. Only
      // this session's, and only for path checks; the command itself still asks.
      const contextDirectory = ctx.extra?.guidanceContext === true
        ? await fs.promises.realpath(GuidanceContext.directory(ctx.sessionID)).catch(() => undefined)
        : undefined
      // Folders granted with folder_access skip the external_directory ask.
      if (!Instance.containsPath(cwd) && !FolderGrants.find(ctx.sessionID, cwd)) directories.add(cwd)
      const patterns = new Set<string>()
      const always = new Set<string>()

      for (const node of tree.rootNode.descendantsOfType("command")) {
        if (!node) continue

        // Get full command text including redirects if present
        let commandText = node.parent?.type === "redirected_statement" ? node.parent.text : node.text

        const command = []
        for (let i = 0; i < node.childCount; i++) {
          const child = node.child(i)
          if (!child) continue
          if (
            child.type !== "command_name" &&
            child.type !== "word" &&
            child.type !== "string" &&
            child.type !== "raw_string" &&
            child.type !== "concatenation"
          ) {
            continue
          }
          command.push(child.text)
        }

        // not an exhaustive list, but covers most common cases
        if (["cd", "rm", "cp", "mv", "mkdir", "touch", "chmod", "chown", "cat"].includes(command[0])) {
          for (const arg of command.slice(1)) {
            if (arg.startsWith("-") || (command[0] === "chmod" && arg.startsWith("+"))) continue
            const resolved = await $`realpath ${arg}`
              .cwd(cwd)
              .quiet()
              .nothrow()
              .text()
              .then((x) => x.trim())
            log.info("resolved path", { arg, resolved })
            if (resolved) {
              // Git Bash on Windows returns Unix-style paths like /c/Users/...
              const normalized =
                process.platform === "win32" && resolved.match(/^\/[a-z]\//)
                  ? resolved.replace(/^\/([a-z])\//, (_, drive) => `${drive.toUpperCase()}:\\`).replace(/\//g, "\\")
                  : resolved
              const ownContext = contextDirectory !== undefined &&
                (normalized === contextDirectory || normalized.startsWith(contextDirectory + path.sep))
              if (!ownContext && !Instance.containsPath(normalized) && !FolderGrants.find(ctx.sessionID, normalized)) {
                const dir = (await Filesystem.isDir(normalized)) ? normalized : path.dirname(normalized)
                directories.add(dir)
              }
            }
          }
        }

        // cd covered by above check
        if (command.length && command[0] !== "cd") {
          patterns.add(commandText)
          always.add(BashArity.prefix(command).join(" ") + " *")
        }
      }

      if (directories.size > 0) {
        const globs = Array.from(directories).map((dir) => path.join(dir, "*"))
        await ctx.ask({
          permission: "external_directory",
          patterns: globs,
          always: globs,
          metadata: {},
        })
      }

      if (patterns.size > 0) {
        await ctx.ask({
          permission: "bash",
          patterns: Array.from(patterns),
          always: Array.from(always),
          metadata: {},
        })
      }

      // Deletes in a folder granted without request_delete move to
      // <root>/_to_delete/ (decision 10). A plain rm/rmdir/unlink list is
      // carried out here as moves; any other shape that deletes there is
      // refused before it runs. Sessions without grants skip this entirely.
      if (FolderGrants.list(ctx.sessionID).length > 0) {
        const redirect = trashRedirect(tree.rootNode, cwd, ctx.sessionID)
        if (redirect) {
          const output = redirect.output
          ctx.metadata({ metadata: { output, description: params.description } })
          return {
            title: params.description,
            metadata: { output, exit: redirect.exit, description: params.description },
            output,
          }
        }
        // The sandbox may write in a granted folder, so a delete the parser
        // above can't see (an interpreter's remove call, rsync --delete, a
        // move to /dev/null) would skip _to_delete. When the command reaches
        // such a folder and names a delete-class verb anywhere, the person
        // approves it first: `folder_delete` is a permanent-delete class
        // (confirm_now), asked in every mode, never remembered.
        const reached = disguisedDelete(params.command, cwd, ctx.sessionID)
        if (reached) {
          await ctx.ask({
            permission: FOLDER_DELETE_PERMISSION,
            patterns: [params.command],
            always: [],
            metadata: {
              summary: `Run a command that may delete files for good in ${reached.map((r) => path.basename(r) || r).join(", ")}`,
              command: params.command,
              folders: reached,
            },
          })
        }
      }

      ctx.abort.throwIfAborted()
      const guidanceCtx = ctx
      const guidanceOutput = await GuidanceShell.execute(params.command, guidanceCtx, timeout)
      if (guidanceOutput !== undefined) return {
        title: params.description, metadata: { output: guidanceOutput, description: params.description }, output: guidanceOutput,
        attachments: GuidanceShell.takeAttachments(ctx),
      }
      const shellEnv = await Plugin.trigger(
        "shell.env",
        { cwd, sessionID: ctx.sessionID, callID: ctx.callID },
        { env: {} },
      )
      // Commands never inherit gizzi's credentials wholesale: an allowlisted
      // base env, minus anything credential-shaped, plus the user's
      // bash.env_passthrough opt-ins and plugin-provided shell.env values.
      const passthrough = (await Config.get().catch(() => undefined))?.bash?.env_passthrough ?? []
      // A credential-named opt-in passes only once the person approves that exact name.
      const approvedSecrets = await approveEnvSecrets(ctx, ShellEnv.requestedSecrets(process.env, passthrough))
      // A cloud code environment adds its .env vars, secrets and network-policy
      // proxy here ({} for local sessions).
      const sessionEnv = EnvironmentRuntime.toolEnv(ctx.sessionID)
      // The bot's own keys for this turn ({} for every other session). Read
      // once: a background command keeps its mask after the turn ends.
      const botKeys = BotToolSecrets.env(ctx.sessionID)
      ctx.abort.throwIfAborted()
      const bridge = ctx.extra?.guidanceCapabilityToken ? await GuidanceShell.transport(ctx) : undefined
      await using _bridge = { [Symbol.asyncDispose]: async () => { await bridge?.dispose() } }
      const childEnv = ShellEnv.child(process.env, { ...shellEnv.env, ...botKeys, ...sessionEnv }, passthrough, approvedSecrets)
      if (bridge) Object.assign(childEnv, bridge.env, { PATH: `${bridge.env.ALLTERNIT_GUIDANCE_BIN}${path.delimiter}${childEnv.PATH ?? process.env.PATH ?? ""}` })
      redactor = new SecretRedactor([...ShellEnv.secretValues(childEnv), ...Object.values(botKeys)])

      // The marker Gizzi's other shells set (ink-app/utils/Shell.ts): a command can tell an agent runs it.
      childEnv.GIZZI_CODE = "1"

      // ── VM Session execution ───────────────────────────────────────────────
      // When GIZZI_VM_SESSIONS is enabled (or the session has an active VM),
      // route ALL bash execution through the provisioned VM instead of spawning
      // a local subprocess. This matches gizzi-code's cloud session model where
      // the entire agent session runs inside a dedicated VM.
      //
      // Auto-provision on first bash call when GIZZI_VM_SESSIONS is set.
      if (!VmSession.get(ctx.sessionID) && VmSession.isEnabled()) {
        try {
          await VmSession.provision(ctx.sessionID, {
            workdir: cwd,
            networkEnabled: true,
          })
        } catch (err) {
          if (ctx.extra?.guidanceCapabilityToken) throw new Error("Guidance VM placement unavailable; local fallback refused", { cause: err })
          log.warn("VM auto-provision failed, falling back to local execution", {
            error: err instanceof Error ? err.message : String(err),
            sessionID: ctx.sessionID,
          })
        }
      }
      const vmState = VmSession.get(ctx.sessionID)
      if (vmState && params.run_in_background) {
        throw new Error("run_in_background is not supported while this session runs commands in a VM.")
      }
      if (vmState) {
        try {
          log.info("routing through VM session", {
            sessionID: ctx.sessionID,
            vmSessionId: vmState.sessionId,
            vmBacked: vmState.vmBacked,
            command: params.command.slice(0, 100),
          })

          ctx.metadata({ metadata: { output: "", description: params.description } })

          // Translate the host absolute cwd to a VM-relative path inside /workspace.
          // git-cloned: /host/project/src  →  /workspace/src
          // bind-mounted: path is the same inside the VM
          const vmWorkdir = params.workdir
            ? (() => {
                const rel = path.relative(vmState.workdir, params.workdir)
                // If relative escapes the workdir root, fall back to workspace root
                return rel.startsWith("..") ? vmState.workspacePath : path.join(vmState.workspacePath, rel)
              })()
            : undefined

          const vmEnv = { ...(shellEnv.env as Record<string, string>), ...botKeys, ...EnvironmentRuntime.toolEnv(ctx.sessionID, { proxy: false }) }
          redactor = new SecretRedactor([...ShellEnv.secretValues(childEnv), ...ShellEnv.secretValues(vmEnv), ...Object.values(botKeys)])
          const vmResult = await VmSession.exec(
            ctx.sessionID,
            params.command,
            {
              env: vmEnv,
              timeoutSecs: Math.ceil(timeout / 1000),
              workdir: vmWorkdir,
            },
            ctx.abort,
          )

          const combinedOutput = vmResult.stderr
            ? `${vmResult.stdout}\n[STDERR]\n${vmResult.stderr}`
            : vmResult.stdout

          ctx.metadata({
            metadata: {
              output:
                combinedOutput.length > MAX_METADATA_LENGTH
                  ? combinedOutput.slice(0, MAX_METADATA_LENGTH) + "\n\n..."
                  : combinedOutput,
              exit: vmResult.exitCode,
              description: params.description,
              vm_backed: vmResult.vmBacked,
            },
          })

          return {
            title: params.description,
            metadata: {
              output:
                combinedOutput.length > MAX_METADATA_LENGTH
                  ? combinedOutput.slice(0, MAX_METADATA_LENGTH) + "\n\n..."
                  : combinedOutput,
              exit: vmResult.exitCode,
              description: params.description,
            },
            output: combinedOutput,
          }
        } catch (err) {
          // The API host may now be refusing to execute unsandboxed (see
          // vm_session_routes.rs's fail-closed change) if its VM driver died
          // mid-session, or the request failed outright. Never treat this as
          // "ran fine" — fall through to the local, OS-sandboxed path below
          // rather than surfacing a bare crash or (worse) trusting a result
          // that might have run unsandboxed on a shared host.
          if (ctx.extra?.guidanceCapabilityToken) throw new Error("Guidance VM execution unavailable; local fallback refused", { cause: err })
          log.warn("VM session exec failed, falling back to local sandboxed execution", {
            error: err instanceof Error ? err.message : String(err),
            sessionID: ctx.sessionID,
          })
        }
      }
      // ── End VM Session execution ───────────────────────────────────────────

      // ── Sandbox wrapping ───────────────────────────────────────────────────
      // Sandboxed by default (bwrap on Linux, sandbox-exec on macOS) — same as
      // gizzi-code. GIZZI_SANDBOX_DISABLE (or an explicit per-session /sandbox
      // toggle) is the only opt-out. If sandboxing is enabled but no isolation
      // driver is available on a platform that's supposed to support one
      // (Linux without bwrap), this fails closed — it throws rather than
      // silently running the command unsandboxed.
      let sandboxState = SessionSandbox.ensureDefault(ctx.sessionID, [cwd])
      // Folders granted with folder_access (here or in the root session) are
      // writable; a session on the shared default gets its own copy.
      const grants = FolderGrants.list(ctx.sessionID)
      if (sandboxState?.enabled && grants.length > 0) {
        for (const g of grants) FolderGrants.allowSandboxWrites(ctx.sessionID, g.root)
        sandboxState = SessionSandbox.getEffective(ctx.sessionID) ?? sandboxState
      }
      if (sandboxState?.enabled && contextDirectory !== undefined) {
        FolderGrants.allowSandboxWrites(ctx.sessionID, contextDirectory)
        sandboxState = SessionSandbox.getEffective(ctx.sessionID) ?? sandboxState
      }
      const sandboxEnabled = sandboxState?.enabled ?? false

      let proc: ReturnType<typeof spawn>

      if (sandboxEnabled && process.platform !== "win32") {
        const driver = Sandbox.detect()
        if (driver === "none") {
          throw new Error(
            "Sandbox is enabled by default but no isolation driver is available on this platform. " +
              "Install bubblewrap (e.g. `apt install bubblewrap`) to sandbox Bash, or set " +
              "GIZZI_SANDBOX_DISABLE=1 / pass --dangerously-skip-sandbox to run unsandboxed intentionally.",
          )
        }

        const wrapped = await Sandbox.wrap({
          command: params.command,
          shell,
          cwd,
          sessionID: ctx.sessionID,
          policy: sandboxState!.policy,
          ...(bridge ? { ipc: {
            directory: bridge.env.ALLTERNIT_GUIDANCE_BIN,
            socketPath: bridge.env.ALLTERNIT_GUIDANCE_SOCKET,
          } } : {}),
        })
        if (!wrapped) {
          throw new Error("Sandbox driver became unavailable while wrapping the command.")
        }

        log.info("sandbox active", { driver, sessionID: ctx.sessionID })
        proc = spawn(wrapped.bin, wrapped.args, {
          cwd,
          env: childEnv,
          stdio: ["ignore", "pipe", "pipe"],
          // Don't use detached with bwrap/sandbox-exec — --die-with-parent handles cleanup
          detached: false,
        })
        ProcessRegistry.track(proc, { label: "bash-sandbox" })
      } else {
        proc = spawn(params.command, {
          shell,
          cwd,
          env: childEnv,
          stdio: ["ignore", "pipe", "pipe"],
          detached: process.platform !== "win32",
        })
        ProcessRegistry.track(proc, { label: "bash", group: process.platform !== "win32" })
      }
      // ── End sandbox wrapping ───────────────────────────────────────────────

      if (params.run_in_background) {
        return runInBackground(proc, {
          sessionID: ctx.sessionID,
          callID: ctx.callID,
          command: params.command,
          description: params.description || params.command,
          redact: (text) => redactor.text(text),
        })
      }

      let output = ""

      // Initialize metadata with empty output
      ctx.metadata({
        metadata: {
          output: "",
          description: params.description,
        },
      })

      const append = (chunk: Buffer) => {
        output += chunk.toString()
        const shown = redactor.text(output)
        ctx.metadata({
          metadata: {
            // truncate the metadata to avoid GIANT blobs of data (has nothing to do w/ what agent can access)
            output: shown.length > MAX_METADATA_LENGTH ? shown.slice(0, MAX_METADATA_LENGTH) + "\n\n..." : shown,
            description: params.description,
          },
        })
      }

      proc.stdout?.on("data", append)
      proc.stderr?.on("data", append)

      let timedOut = false
      let aborted = false
      let exited = false

      const kill = () => Shell.killTree(proc, { exited: () => exited })

      if (ctx.abort.aborted) {
        aborted = true
        await kill()
      }

      const abortHandler = () => {
        aborted = true
        void kill()
      }

      ctx.abort.addEventListener("abort", abortHandler, { once: true })

      const timeoutTimer = setTimeout(() => {
        timedOut = true
        void kill()
      }, timeout + 100)

      await new Promise<void>((resolve, reject) => {
        const cleanup = () => {
          clearTimeout(timeoutTimer)
          ctx.abort.removeEventListener("abort", abortHandler)
        }

        proc.once("exit", () => {
          exited = true
          cleanup()
          resolve()
        })

        proc.once("error", (error) => {
          exited = true
          cleanup()
          reject(error)
        })
      })

      const resultMetadata: string[] = []

      if (timedOut) {
        resultMetadata.push(`bash tool terminated command after exceeding timeout ${timeout} ms`)
      }

      if (aborted) {
        resultMetadata.push("User aborted the command")
      }

      if (resultMetadata.length > 0) {
        output += "\n\n<bash_metadata>\n" + resultMetadata.join("\n") + "\n</bash_metadata>"
      }

      return {
        title: params.description,
        metadata: {
          output: output.length > MAX_METADATA_LENGTH ? output.slice(0, MAX_METADATA_LENGTH) + "\n\n..." : output,
          exit: proc.exitCode,
          description: params.description,
        },
        output,
        attachments: GuidanceShell.takeAttachments(ctx),
      }
      })()
      return redactBashResult(result, redactor)
    },
  }
})

/** The tool result with stdout/stderr masked (the model and the UI see the same masked text). */
function redactBashResult(result: BashResult, redactor: SecretRedactor): BashResult {
  return {
    ...result,
    output: redactor.text(result.output),
    metadata: { ...result.metadata, output: redactor.text(result.metadata.output) },
  }
}

/** `env_secret`: the person approves passing a credential-named variable to commands. */
export const ENV_SECRET_PERMISSION = "env_secret"

/**
 * Ask once per variable name (remembered for the session when the person chooses "always"):
 * `bash.env_passthrough` / GIZZI_BASH_ENV_PASSTHROUGH may name a credential, but it reaches a
 * command only after this approval. A refusal runs the command without those variables.
 */
async function approveEnvSecrets(ctx: Tool.Context, names: string[]): Promise<string[]> {
  if (names.length === 0) return []
  try {
    await ctx.ask({
      permission: ENV_SECRET_PERMISSION,
      patterns: names,
      always: names,
      metadata: {
        summary: `Pass ${names.join(", ")} to this command (its value stays hidden from the model)`,
        variables: names,
      },
    })
    return names
  } catch (error) {
    log.info("env_passthrough credentials not approved; the command runs without them", { names })
    return []
  }
}

// A background shell is a durable BackgroundTask (kind "shell"): its output
// tail streams as `background.task.updated`, it settles on exit, and
// task_stop / the cancel route kill its process tree.
export async function runInBackground(
  proc: ReturnType<typeof spawn>,
  input: { sessionID: string; callID?: string; command: string; description: string; redact?: (text: string) => string },
): Promise<BashResult> {
  const header = `$ ${input.command}\n`
  let body = ""
  let exited = false
  let cancelled = false
  let pending: ReturnType<typeof setTimeout> | undefined

  // Async tools: the call answers at once with a running result and the shell's
  // exit is the late result (AsyncCalls owns the BackgroundTask row, kind "tool").
  const handle = AsyncCalls.detach(input.sessionID, input.callID, {
    policy: "explicit",
    settle: "handle",
    kill: async () => {
      cancelled = true
      await Shell.killTree(proc, { exited: () => exited })
    },
    firstText: (ref) =>
      `Started ${ref}. The command is still running; its result will arrive later. Use task_output to read its output and task_stop to stop it.`,
  })
  if (handle) {
    const redactText = input.redact ?? ((text: string) => text)
    const out = (chunk: Buffer) => handle.progress(redactText(chunk.toString()), "append")
    proc.stdout?.on("data", out)
    proc.stderr?.on("data", out)
    const finish = (error?: string) => {
      exited = true
      if (cancelled) return
      if (error) handle.fail(new Error(error))
      else handle.complete({ title: input.description, output: "Exited with code 0", metadata: { description: input.description, background: true } })
    }
    proc.once("exit", (code, signal) => {
      if (code === 0) finish()
      else finish(signal ? `Terminated by ${signal}` : `Exited with code ${code}`)
    })
    proc.once("error", (error) => finish(error.message))
    return {
      title: input.description,
      metadata: { output: "", description: input.description, background: true, backgroundTaskID: handle.ref },
      output: `Started ${handle.ref}. The command is still running; its result will arrive later.`,
    }
  }

  const taskID = Identifier.ascending("task")
  await BackgroundTask.create({
    id: taskID,
    parentSessionID: input.sessionID,
    kind: "shell",
    description: input.description,
  })
  BackgroundTask.onCancel(taskID, async () => {
    cancelled = true
    await Shell.killTree(proc, { exited: () => exited })
  })

  const redact = input.redact ?? ((text: string) => text)
  const snapshot = () => redact(header + BackgroundTask.tail(body, BackgroundTask.MAX_LIVE_OUTPUT - header.length))
  const flush = () => {
    pending = undefined
    void BackgroundTask.progress(taskID, snapshot()).catch((error) => {
      log.warn("background shell progress failed", { taskID, error })
    })
  }
  const append = (chunk: Buffer) => {
    body = BackgroundTask.tail(body + chunk.toString())
    pending ??= setTimeout(flush, 500)
  }
  proc.stdout?.on("data", append)
  proc.stderr?.on("data", append)

  const settle = (error?: string) => {
    exited = true
    if (pending) clearTimeout(pending)
    pending = undefined
    if (cancelled) return
    const settled = error ? BackgroundTask.fail(taskID, error, snapshot()) : BackgroundTask.complete(taskID, snapshot())
    settled.catch((err) => log.error("background shell settlement failed", { taskID, error: err }))
  }
  proc.once("exit", (code, signal) => {
    if (code === 0) settle()
    else settle(signal ? `Terminated by ${signal}` : `Exited with code ${code}`)
  })
  proc.once("error", (error) => settle(error.message))

  return {
    title: input.description,
    metadata: { output: "", description: input.description, background: true, backgroundTaskID: taskID },
    output: [
      `background_task_id: ${taskID}`,
      "status: running",
      "The command is running in the background. Use task_output to read its output and task_stop to stop it.",
    ].join("\n"),
  }
}

// ── Deletes in granted outside folders (Wave C decision 10) ───────────────
//
// A folder the person granted with folder_access but not request_delete
// keeps its files: a delete there moves the entry to <root>/_to_delete/,
// keeping its relative path. The bash tool carries out a plain list of
// rm / rmdir / unlink commands (literal paths, joined by `&&` or `;`) as those
// moves itself, without running a shell. Any other command shape that deletes
// in such a folder (globs, variables, pipes, find -delete, xargs rm, git
// clean, a `cd` into the folder) is refused before it runs, with a message
// saying what to do. Deletes in the project, in ungranted folders and in
// folders granted with request_delete run as before. This is an
// application-layer check: the catastrophic floor and the action reviewer
// still apply on top of it.

type ShellNode = {
  type: string
  text: string
  isNamed: boolean
  childCount: number
  child(index: number): ShellNode | null
}

const DELETE_PROGRAMS = new Set(["rm", "rmdir", "unlink", "shred", "srm", "trash", "trash-put"])
/** A nested script (`sh -c "rm ..."`, `eval`) is opaque: a delete mention in it counts. */
const SHELLS = new Set(["sh", "bash", "zsh", "dash", "ksh", "fish", "eval"])
const DELETE_MENTION = /(^|[^\w.-])(rm|rmdir|unlink|trash(-put)?|shred|srm)([^\w.-]|$)|\bgit\b.*\b(clean|rm)\b|-delete\b/
const PLAIN_DELETES = new Set(["rm", "rmdir", "unlink"])
const WRAPPERS = new Set(["sudo", "doas", "env", "command", "nice", "nohup", "time", "exec", "builtin"])

type ShellWord = { raw: string; value?: string }
type ShellCommand = { name: string; args: ShellWord[]; plain: boolean }

/** The literal value of a word, or undefined when the shell would expand it. */
function literalWord(node: ShellNode): string | undefined {
  const text = node.text
  switch (node.type) {
    case "command_name": {
      const inner = node.childCount === 1 ? node.child(0) : null
      return inner ? literalWord(inner) : undefined
    }
    case "word":
    case "number":
      if (/[*?[\]{}$`]/.test(text)) return undefined
      return text.replace(/\\(.)/g, "$1")
    case "raw_string":
      return text.slice(1, -1)
    case "string":
      if (/[$`]/.test(text)) return undefined
      return text.slice(1, -1).replace(/\\(["\\$`])/g, "$1")
    default:
      return undefined
  }
}

function collectCommands(node: ShellNode, out: ShellCommand[]) {
  if (node.type === "command") {
    let name = ""
    const args: ShellWord[] = []
    let plain = true
    for (let i = 0; i < node.childCount; i++) {
      const child = node.child(i)
      if (!child) continue
      if (child.type === "command_name") {
        const value = literalWord(child)
        name = path.basename(value ?? child.text)
        if (value === undefined) plain = false
        continue
      }
      if (child.type === "word" || child.type === "string" || child.type === "raw_string" || child.type === "number") {
        const value = literalWord(child)
        if (value === undefined) plain = false
        args.push({ raw: child.text, value })
        continue
      }
      if (!child.isNamed) continue
      // variable assignments, expansions, concatenations, here-strings...
      plain = false
      args.push({ raw: child.text })
    }
    out.push({ name, args, plain })
  }
  for (let i = 0; i < node.childCount; i++) {
    const child = node.child(i)
    if (child) collectCommands(child, out)
  }
}

/** Only commands joined by `&&`, `;` or newlines: no pipes, redirects, subshells or `||`. */
function simpleList(node: ShellNode): boolean {
  for (let i = 0; i < node.childCount; i++) {
    const child = node.child(i)
    if (!child) continue
    if (child.type === "command" || child.type === "comment") continue
    if (child.type === "list") {
      if (!simpleList(child)) return false
      continue
    }
    if (!child.isNamed && (child.type === "&&" || child.type === ";" || child.type === "\n")) continue
    return false
  }
  return true
}

function deletes(cmd: ShellCommand): boolean {
  const words = cmd.args.map((a) => a.value ?? a.raw)
  const names = words.map((w) => path.basename(w.replace(/^["']|["']$/g, "")))
  if (DELETE_PROGRAMS.has(cmd.name)) return true
  if (cmd.name === "find") {
    if (words.includes("-delete")) return true
    return words.some((w, i) => ["-exec", "-execdir", "-ok", "-okdir"].includes(w) && DELETE_PROGRAMS.has(names[i + 1] ?? ""))
  }
  if (cmd.name === "git") return words.includes("clean") || words.includes("rm")
  if (SHELLS.has(cmd.name)) return DELETE_MENTION.test(cmd.args.map((a) => a.raw).join(" "))
  if (cmd.name === "xargs" || WRAPPERS.has(cmd.name)) return names.some((n) => DELETE_PROGRAMS.has(n))
  return false
}

export type TrashRedirect = { output: string; exit: number }

/**
 * Plan (and, for a plain rm list, carry out) the deletes in a command that
 * touch a folder granted without request_delete. Returns undefined when the
 * command touches no such folder (it runs as usual). Throws when it does but
 * isn't a plain rm list, or when a move would leave the folder.
 */
export function trashRedirect(root: ShellNode, cwd: string, sessionID: string): TrashRedirect | undefined {
  const commands: ShellCommand[] = []
  collectCommands(root, commands)
  const deleting = commands.filter(deletes)
  if (!deleting.length) return undefined

  const trashRoot = (target: string): string | undefined => {
    const d = FolderGrants.disposition(sessionID, target)
    return d.kind === "trash" ? d.grant.root : undefined
  }
  const touched = new Set<string>()
  const cwdRoot = trashRoot(cwd)
  const trashRoots = FolderGrants.list(sessionID)
    .filter((g) => !g.delete)
    .map((g) => g.root)
  // Starts with an expansion ($VAR, `cmd`, $(cmd)): it could point anywhere.
  const anywhere = (raw: string) => /^["']?[$`]/.test(raw)
  for (const cmd of commands) {
    if (cmd.name !== "cd") continue
    for (const arg of cmd.args) {
      if (arg.value === undefined && anywhere(arg.raw)) {
        for (const r of trashRoots) touched.add(r)
        continue
      }
      const prefix = arg.value ?? arg.raw.replace(/^["']/, "").split(/[*?[{$`]/)[0] ?? ""
      const r = trashRoot(FolderGrants.absolute(prefix || ".", cwd))
      if (r) touched.add(r)
    }
  }
  for (const cmd of deleting) {
    if (SHELLS.has(cmd.name)) {
      for (const r of trashRoots) touched.add(r)
      continue
    }
    for (const arg of cmd.args) {
      if (arg.value !== undefined) {
        if (arg.value.startsWith("-")) continue
        const r = trashRoot(FolderGrants.absolute(arg.value, cwd))
        if (r) touched.add(r)
        continue
      }
      // Not literal: judge by the fixed part before the first expansion or
      // glob (a leading glob is relative to the working directory).
      if (anywhere(arg.raw)) {
        for (const r of trashRoots) touched.add(r)
        continue
      }
      const prefix = arg.raw.replace(/^["']/, "").split(/[*?[{$`]/)[0] ?? ""
      const dir = !prefix ? "." : prefix.endsWith("/") ? prefix : path.dirname(prefix)
      const r = trashRoot(FolderGrants.absolute(dir, cwd))
      if (r) touched.add(r)
    }
    // find, xargs rm, git clean and wrapped deletes act on the working
    // directory when they name no path.
    if (cwdRoot && !PLAIN_DELETES.has(cmd.name)) touched.add(cwdRoot)
  }
  if (!touched.size) return undefined

  const roots = [...touched]
  const refuse = (why: string) =>
    new Error(
      [
        `${why} ${roots.join(", ")} ${roots.length === 1 ? "was" : "were"} granted without delete permission, so deletes there move files to ${FolderGrants.TRASH_DIR}/ inside that folder instead.`,
        `Run the delete on its own as plain rm, rmdir or unlink commands with literal paths (no globs, variables, pipes, find, xargs or cd), joined only by && or ;. Or call folder_access with action request_delete for the folder if it must be deleted for real. Nothing ran.`,
      ].join(" "),
    )

  const plain =
    simpleList(root) && commands.every((c) => PLAIN_DELETES.has(c.name) && c.plain && c.args.every((a) => a.value !== undefined))
  if (!plain) throw refuse("This command deletes in a granted folder in a way that can't be redirected.")

  type Step = { line: string } | { plan: FolderGrants.TrashPlan; target: string }
  const steps: Step[] = []
  let exit = 0
  for (const cmd of commands) {
    let recursive = false
    let force = false
    let dirFlag = false
    let flags = true
    for (const arg of cmd.args) {
      const value = arg.value!
      if (flags && value === "--") {
        flags = false
        continue
      }
      if (flags && value.startsWith("-") && value !== "-") {
        if (value === "--recursive") recursive = true
        else if (value === "--force") force = true
        else if (value === "--dir") dirFlag = true
        else if (!value.startsWith("--")) {
          if (/[rR]/.test(value)) recursive = true
          if (value.includes("f")) force = true
          if (value.includes("d")) dirFlag = true
        }
        continue
      }
      const target = FolderGrants.absolute(value, cwd)
      const d = FolderGrants.disposition(sessionID, target)
      if (d.kind !== "trash") {
        throw refuse(`${value} is not in a folder granted without delete permission, but this command also deletes in one.`)
      }
      let st: Stats | undefined
      try {
        st = fs.lstatSync(target)
      } catch {
        st = undefined
      }
      const fail = (msg: string) => {
        exit = 1
        steps.push({ line: `${cmd.name}: ${value}: ${msg}` })
      }
      if (!st) {
        if (cmd.name === "rm" && force) continue
        fail("No such file or directory")
        continue
      }
      const isDir = st.isDirectory()
      if (cmd.name === "rmdir") {
        if (!isDir) {
          fail("Not a directory")
          continue
        }
        if (!emptyDir(target)) {
          fail("Directory not empty")
          continue
        }
      } else if (cmd.name === "unlink") {
        if (isDir) {
          fail("is a directory")
          continue
        }
      } else if (isDir && !recursive && !(dirFlag && emptyDir(target))) {
        fail(dirFlag ? "Directory not empty" : "is a directory")
        continue
      }
      // Throws TrashRefused (a symlink out of the folder, a symlinked
      // _to_delete): planned for every target before anything moves.
      steps.push({ plan: FolderGrants.planTrash(d.grant.root, target), target: value })
    }
  }

  const moved: string[] = []
  const errors: string[] = []
  for (const step of steps) {
    if ("line" in step) {
      errors.push(step.line)
      continue
    }
    try {
      const dest = FolderGrants.applyTrash(step.plan)
      moved.push(`- ${step.plan.from} -> ${dest}`)
    } catch (error) {
      exit = 1
      errors.push(`${step.target}: ${error instanceof Error ? error.message : String(error)}`)
    }
  }
  const lines: string[] = []
  if (moved.length) {
    lines.push(
      `Moved to ${FolderGrants.TRASH_DIR}/ instead of deleting (the folder was granted without delete permission; nothing was deleted):`,
      ...moved,
    )
  }
  if (errors.length) lines.push(...errors)
  lines.push(
    `Tell the person the files are in ${roots.map((r) => path.join(r, FolderGrants.TRASH_DIR)).join(", ")}. To delete for real, call folder_access with action request_delete for the folder.`,
  )
  return { output: lines.join("\n"), exit }
}

/**
 * Permission class of the ask for a command that may delete in a folder
 * granted without request_delete in a way trashRedirect can't see. The
 * action reviewer classifies the name as a permanent delete (confirm_now).
 */
export const FOLDER_DELETE_PERMISSION = "folder_delete"

/** A delete-class verb anywhere in the text: programs, interpreter calls, flags. */
const DISGUISED_DELETE =
  /(^|[^\w-])(rm|rmdir|unlink|unlinkSync|rmSync|rmdirSync|rmtree|removedirs|remove_tree|rm_rf|rm_r|rimraf|del|delete|deleteSync|remove|trash|send2trash|shred|srm|truncate)([^\w-]|$)|-delete\b|\bmv\b[^;&|\n]*\s\/dev\/null\b/

/**
 * The folders granted without request_delete that a command may delete in
 * without trashRedirect seeing it: it names a delete-class verb (see
 * DISGUISED_DELETE) and runs in such a folder, names a path in one, or starts
 * an argument with an expansion that could point anywhere. Undefined when
 * there is nothing to ask. Paths built at run time inside a script, or a
 * script file run from disk, are not seen.
 */
export function disguisedDelete(command: string, cwd: string, sessionID: string): string[] | undefined {
  if (!DISGUISED_DELETE.test(command)) return undefined
  const roots = FolderGrants.list(sessionID)
    .filter((g) => !g.delete)
    .map((g) => g.root)
  if (!roots.length) return undefined
  const touched = new Set<string>()
  const trashRoot = (target: string) => {
    const d = FolderGrants.disposition(sessionID, target)
    if (d.kind === "trash") touched.add(d.grant.root)
  }
  trashRoot(cwd)
  for (const root of roots) if (command.includes(root)) touched.add(root)
  const home = os.homedir()
  const tokens = command.split(/[\s'"`;|&()<>,=]+/).filter(Boolean).slice(0, 400)
  for (const token of tokens) {
    if (token.startsWith("-")) continue
    const expanded = token.replace(/^\$\{?HOME\}?(?=\/|$)/, home)
    if (expanded.startsWith("$")) {
      for (const r of roots) touched.add(r)
      continue
    }
    if (/[$*?[\]{}]/.test(expanded)) {
      const prefix = expanded.split(/[$*?[\]{}]/)[0] ?? ""
      trashRoot(FolderGrants.absolute(prefix || ".", cwd))
      continue
    }
    trashRoot(FolderGrants.absolute(expanded, cwd))
  }
  return touched.size ? [...touched] : undefined
}

function emptyDir(p: string): boolean {
  try {
    return fs.readdirSync(p).length === 0
  } catch {
    return false
  }
}

/** Bound the requested timeout by actual remaining task time, with no false hard-cap claim. */
export function boundedCommandTimeout(requested: number | undefined, remaining = Infinity) {
  if (requested !== undefined && (!Number.isFinite(requested) || requested <= 0)) throw new Error("Command timeout must be positive and finite")
  if (Number.isNaN(remaining) || remaining <= 0) throw new Error("Task deadline exhausted")
  return Math.max(1, Math.min(requested ?? DEFAULT_TIMEOUT, remaining, 2_147_483_547))
}
