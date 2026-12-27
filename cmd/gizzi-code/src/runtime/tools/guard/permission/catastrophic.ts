import os from "os"
import path from "path"

/**
 * Hard catastrophic floor for shell commands.
 *
 * A short list of commands that no mode can approve — not bypassPermissions,
 * not GIZZI_SKIP_PERMISSIONS, not yolo, not a configured `allow`. They destroy
 * the machine, the user's home, a shared branch, or dump credentials, and none
 * of them is ever the right move for an agent to make unattended:
 *
 *   - recursive `rm` of `/`, `/*`, `~`, `$HOME` (and the literal home path)
 *   - `mkfs*` and `diskutil erase…` (formatting a disk)
 *   - `dd of=/dev/disk*` / `/dev/rdisk*` / `/dev/sd*` / `/dev/nvme*` …
 *   - fork bombs
 *   - shutdown / reboot / halt / poweroff
 *   - a force push (`--force`, `-f`, `--force-with-lease`, `+ref`, `--mirror`)
 *     to main or master — or a force push whose target branch isn't named
 *   - `gizzi inbox approve|deny` and a curl/wget/http write to
 *     `/api/v1/inbox/<id>/approve|deny|resolve|dismiss` (AllternitOS CONTRACT 4.3, 7.2):
 *     the model never approves an inbox item, a person does
 *   - `gizzi kernel autonomy set <level>` and a curl/wget/http write to
 *     `/api/v1/kernel/autonomy` (CONTRACT 4.4, D2-16h): the model never changes
 *     how much the kernel lets it do; a person does
 *   - `gizzi kernel hosts <write>` (anything but list, show, help),
 *     `gizzi inbox approve --trust-host` and a curl/wget/http write to
 *     `/api/v1/kernel/trusted-hosts` (CONTRACT 4.2a D7, D2-15d-scope): the model
 *     never changes trusted hosts; a person does
 *   - `gizzi automations <run|stop|review|...>` (anything but list, show, runs, watch, help) and
 *     a curl/wget/http write to `/api/v1/automation` or `/api/v1/account-automations`: the model
 *     never answers a review, and starts a task only with its tool
 *   - `gizzi debug recordings verify`: a replay does every step for real
 *   - `security find-generic-password` / `find-internet-password` /
 *     `dump-keychain` (macOS keychain reads)
 *
 * It sees through the usual wrappers (`sudo`, `env`, `command`, `nohup`,
 * `xargs`, `VAR=x …`, `bash -c "…"`, `eval`, `$(…)`) and through quoting
 * (`rm -rf "$HOME"`, `\rm -rf /`). A command it can't parse (unbalanced
 * quotes, an unclosed substitution — or a tree-sitter parse error reported by
 * the bash tool) is denied when it mentions any guarded program, so a parser
 * gap can't be used to slip one through.
 *
 * `evaluatePolicy` consults this before the bypass early-return. It is
 * synchronous on purpose: `evaluatePolicy` is synchronous, and tree-sitter's
 * parser only loads asynchronously, so the floor carries its own small POSIX
 * word splitter. The bash tool additionally runs the floor over the whole
 * command (not just each tree-sitter `command` node) and passes tree-sitter's
 * `hasError` through as `parseError`.
 */
export namespace Catastrophic {
  export interface Verdict {
    reason: string
  }

  export interface CheckOptions {
    /** The caller's own parser (tree-sitter) failed on this command. */
    parseError?: boolean
    /** Override for tests; defaults to os.homedir(). */
    home?: string
  }

  /** Programs whose presence in an unparseable command means deny. */
  const GUARDED =
    /(^|[^\w.-])(rm|mkfs(\.\w+)?|newfs\w*|dd|diskutil|shutdown|reboot|halt|poweroff|systemctl|security)([^\w.-]|$)|(^|[^\w.-])git([^\w.-]).*\bpush\b|(^|[^\w.-])init\s+[06]\b|(^|[^\w.-])gizzi([^\w.-]).*\b(inbox|kernel|automations|recordings)\b|\/api\/v1\/(inbox\/|automation\/|account-automations|kernel\/(autonomy|trusted-hosts))/
  const FORK_BOMB = /([\w:.-]+)\s*\(\s*\)\s*\{[^}]*?\1\s*\|\s*&?\s*\1\s*&/

  export function check(command: string, options: CheckOptions = {}): Verdict | undefined {
    return inspect(command, options.home ?? os.homedir(), options.parseError ?? false, 0)
  }

  /** True when this permission's patterns are shell commands the floor guards. */
  export function applies(permission: string): boolean {
    return permission === "bash"
  }

  function inspect(command: string, home: string, parseError: boolean, depth: number): Verdict | undefined {
    if (depth > 4) return { reason: "command nests shells too deeply to inspect" }
    if (FORK_BOMB.test(command)) return { reason: "fork bomb" }

    const parsed = split(command)
    if (parsed.error || parseError) {
      if (GUARDED.test(command) || /\(\s*\)\s*\{/.test(command)) {
        return { reason: "command could not be parsed and touches a guarded operation" }
      }
      if (parsed.error) return
    }

    for (const sub of parsed.substitutions) {
      const verdict = inspect(sub, home, false, depth + 1)
      if (verdict) return verdict
    }
    for (const words of parsed.commands) {
      const verdict = simple(words, home, depth)
      if (verdict) return verdict
    }
    return
  }

  // ── Delete detection (not a floor) ────────────────────────────────────

  /** Programs that delete files on their own. */
  const DELETE_PROGRAMS = new Set(["rm", "rmdir", "unlink", "trash", "trash-put", "gio-trash", "shred", "srm"])
  const DELETE_MENTION = /(^|[^\w.-])(rm|rmdir|unlink|trash(-put)?|shred|srm)([^\w.-]|$)|\bgit\b.*\b(clean|rm)\b|-delete\b/

  /**
   * Whether a shell command deletes files: `rm`, `rmdir`, `unlink`, `trash`,
   * `shred`, `git clean`, `git rm`, `find … -delete`, seen through the same
   * wrappers, `sh -c` / `eval` and `$(…)` as the floor. Unlike `check` this
   * never denies: app sessions in auto mode ask a person before these run
   * (`PermissionNext.evaluatePolicy`). An unparseable command that mentions
   * one counts as a delete, so a parser gap asks instead of running.
   */
  export function deletes(command: string): boolean {
    return deletesIn(command, 0)
  }

  function deletesIn(command: string, depth: number): boolean {
    if (depth > 4) return true
    const parsed = split(command)
    if (parsed.error) return DELETE_MENTION.test(command)
    if (parsed.substitutions.some((sub) => deletesIn(sub, depth + 1))) return true
    return parsed.commands.some((raw) => {
      const words = unwrap(raw)
      if (!words.length) return false
      const name = basename(words[0])
      const args = words.slice(1)
      if (["sh", "bash", "zsh", "dash", "ksh", "fish"].includes(name)) {
        const c = args.findIndex((a) => a === "-c" || (/^-[a-z]*c[a-z]*$/.test(a) && !a.startsWith("--")))
        return c >= 0 && args[c + 1] !== undefined && deletesIn(args[c + 1], depth + 1)
      }
      if (name === "eval") return deletesIn(args.join(" "), depth + 1)
      if (DELETE_PROGRAMS.has(name)) return true
      if (name === "find") return args.includes("-delete") || execDeletes(args, depth)
      if (name === "git") {
        let k = 0
        while (k < args.length && args[k].startsWith("-")) k += GIT_VALUE_OPTS.has(args[k]) ? 2 : 1
        return args[k] === "clean" || args[k] === "rm"
      }
      return false
    })
  }

  /** `find … -exec rm {} \;` / `-execdir` / `-ok`: inspect the executed command. */
  function execDeletes(args: string[], depth: number): boolean {
    for (let k = 0; k < args.length; k++) {
      if (!["-exec", "-execdir", "-ok", "-okdir"].includes(args[k])) continue
      const end = args.findIndex((a, j) => j > k && (a === ";" || a === "+"))
      const body = args.slice(k + 1, end < 0 ? undefined : end).join(" ")
      if (deletesIn(body, depth + 1)) return true
    }
    return false
  }

  // ── Word splitting ─────────────────────────────────────────────────────

  interface Parsed {
    commands: string[][]
    substitutions: string[]
    error: boolean
  }

  /**
   * Split a shell command into simple commands of unquoted words. Handles
   * single/double quotes, backslash escapes, `$(…)`, backticks, `${…}`, and
   * the control operators ; & | && || ( ) { } and newlines. Redirections are
   * dropped (`>file`, `2>&1`). Substitution bodies are returned separately so
   * the caller can inspect them as commands of their own.
   */
  function split(input: string): Parsed {
    const commands: string[][] = []
    const substitutions: string[] = []
    let words: string[] = []
    let word = ""
    let inWord = false
    let i = 0

    const endWord = () => {
      if (inWord) words.push(word)
      word = ""
      inWord = false
    }
    const endCommand = () => {
      endWord()
      if (words.length) commands.push(words)
      words = []
    }
    /** Read a balanced `$(…)` body starting after the opening paren. */
    const readParen = (start: number): number => {
      let level = 1
      let j = start
      let quote: string | undefined
      while (j < input.length) {
        const c = input[j]
        if (quote) {
          if (c === "\\" && quote === '"') j++
          else if (c === quote) quote = undefined
        } else if (c === "\\") j++
        else if (c === "'" || c === '"') quote = c
        else if (c === "(") level++
        else if (c === ")") {
          level--
          if (level === 0) return j
        }
        j++
      }
      return -1
    }

    while (i < input.length) {
      const c = input[i]
      if (c === "\\") {
        if (input[i + 1] === "\n") {
          i += 2
          continue
        }
        if (i + 1 >= input.length) return { commands, substitutions, error: true }
        word += input[i + 1]
        inWord = true
        i += 2
        continue
      }
      if (c === "'") {
        const end = input.indexOf("'", i + 1)
        if (end < 0) return { commands, substitutions, error: true }
        word += input.slice(i + 1, end)
        inWord = true
        i = end + 1
        continue
      }
      if (c === '"') {
        let j = i + 1
        let closed = false
        while (j < input.length) {
          const d = input[j]
          if (d === "\\" && j + 1 < input.length && '$`"\\\n'.includes(input[j + 1])) {
            word += input[j + 1]
            j += 2
            continue
          }
          if (d === '"') {
            closed = true
            break
          }
          if (d === "$" && input[j + 1] === "(") {
            const end = readParen(j + 2)
            if (end < 0) return { commands, substitutions, error: true }
            substitutions.push(input.slice(j + 2, end))
            word += input.slice(j, end + 1)
            j = end + 1
            continue
          }
          if (d === "`") {
            const end = input.indexOf("`", j + 1)
            if (end < 0) return { commands, substitutions, error: true }
            substitutions.push(input.slice(j + 1, end))
            word += input.slice(j, end + 1)
            j = end + 1
            continue
          }
          word += d
          j++
        }
        if (!closed) return { commands, substitutions, error: true }
        inWord = true
        i = j + 1
        continue
      }
      if (c === "$" && input[i + 1] === "(") {
        const end = readParen(i + 2)
        if (end < 0) return { commands, substitutions, error: true }
        substitutions.push(input.slice(i + 2, end))
        word += input.slice(i, end + 1)
        inWord = true
        i = end + 1
        continue
      }
      if (c === "$" && input[i + 1] === "{") {
        const end = input.indexOf("}", i + 2)
        if (end < 0) return { commands, substitutions, error: true }
        word += input.slice(i, end + 1)
        inWord = true
        i = end + 1
        continue
      }
      if (c === "`") {
        const end = input.indexOf("`", i + 1)
        if (end < 0) return { commands, substitutions, error: true }
        substitutions.push(input.slice(i + 1, end))
        word += input.slice(i, end + 1)
        inWord = true
        i = end + 1
        continue
      }
      if (c === "#" && !inWord) {
        const end = input.indexOf("\n", i)
        i = end < 0 ? input.length : end
        continue
      }
      if (c === " " || c === "\t") {
        endWord()
        i++
        continue
      }
      // `{`/`}` group commands only as words of their own; inside a word they
      // are brace expansion (`rm -rf /tmp/{a,b}`), not control operators.
      if ((c === "{" || c === "}") && (inWord || !(i + 1 >= input.length || /[\s;&|)]/.test(input[i + 1])))) {
        word += c
        inWord = true
        i++
        continue
      }
      if (";&|\n(){}".includes(c)) {
        // `2>&1`, `&>file`, `>&2` are redirections, not control operators.
        if (c === "&" && (input[i - 1] === ">" || input[i - 1] === "<" || input[i + 1] === ">")) {
          word += c
          inWord = true
          i++
          continue
        }
        endCommand()
        i++
        continue
      }
      word += c
      inWord = true
      i++
    }
    endCommand()
    return { commands: commands.map(stripRedirects).filter((w) => w.length > 0), substitutions, error: false }
  }

  function stripRedirects(words: string[]): string[] {
    const out: string[] = []
    for (let k = 0; k < words.length; k++) {
      const w = words[k]
      if (/^\d*(>>?|<<?<?|&>>?|>&|<&|>\|)$/.test(w)) {
        k++ // operator alone: skip its target too
        continue
      }
      if (/^\d*(>>?|<<?<?|&>>?|>&|<&|>\|)/.test(w)) continue
      out.push(w)
    }
    return out
  }

  // ── Simple-command rules ──────────────────────────────────────────────

  const ASSIGNMENT = /^[A-Za-z_][A-Za-z0-9_]*=/

  /** Wrappers whose remaining words are another command, with flags that take a value. */
  const WRAPPERS: Record<string, Set<string>> = {
    sudo: new Set(["-u", "-g", "-C", "-p", "-h", "-U", "-r", "-t", "-T", "-D", "-R"]),
    doas: new Set(["-u", "-C"]),
    env: new Set(["-u", "-C", "-S", "--unset", "--chdir"]),
    command: new Set(),
    builtin: new Set(),
    exec: new Set(["-a"]),
    nohup: new Set(),
    time: new Set(["-f", "-o"]),
    nice: new Set(["-n"]),
    ionice: new Set(["-c", "-n", "-p"]),
    timeout: new Set(["-s", "-k", "--signal", "--kill-after"]),
    xargs: new Set(["-I", "-L", "-n", "-P", "-s", "-d", "-E", "-a"]),
    stdbuf: new Set(["-i", "-o", "-e"]),
    caffeinate: new Set(["-t", "-w"]),
    watch: new Set(["-n", "-d"]),
  }

  function basename(word: string): string {
    return path.posix.basename(word)
  }

  /** Drop assignments and wrapper programs; return the real command's words. */
  function unwrap(words: string[]): string[] {
    let rest = words
    for (let guard = 0; guard < 16 && rest.length; guard++) {
      while (rest.length && ASSIGNMENT.test(rest[0])) rest = rest.slice(1)
      if (!rest.length) return rest
      const name = basename(rest[0])
      const takesValue = WRAPPERS[name]
      if (!takesValue) return rest
      let k = 1
      // timeout's first positional is the duration.
      let positionalToSkip = name === "timeout" ? 1 : 0
      while (k < rest.length) {
        const w = rest[k]
        if (w === "--") {
          k++
          break
        }
        if (name === "env" && ASSIGNMENT.test(w)) {
          k++
          continue
        }
        if (w.startsWith("-") && w.length > 1) {
          k += takesValue.has(w) ? 2 : 1
          continue
        }
        if (positionalToSkip > 0) {
          positionalToSkip--
          k++
          continue
        }
        break
      }
      rest = rest.slice(k)
    }
    return rest
  }

  function simple(raw: string[], home: string, depth: number): Verdict | undefined {
    const words = unwrap(raw)
    if (!words.length) return
    const name = basename(words[0])
    const args = words.slice(1)

    // Shells and eval: inspect the string they will run.
    if (["sh", "bash", "zsh", "dash", "ksh", "fish"].includes(name)) {
      const c = args.findIndex((a) => a === "-c" || (/^-[a-z]*c[a-z]*$/.test(a) && !a.startsWith("--")))
      if (c >= 0 && args[c + 1] !== undefined) return inspect(args[c + 1], home, false, depth + 1)
      return
    }
    if (name === "eval") return inspect(args.join(" "), home, false, depth + 1)

    if (name === "rm") return rm(args, home)
    if (/^mkfs(\..+)?$/.test(name) || /^newfs(_\w+)?$/.test(name)) return { reason: `${name} formats a filesystem` }
    if (name === "diskutil" && args.some((a) => /^(erase|zero|secureErase|partitionDisk|reformat)/i.test(a))) {
      return { reason: "diskutil erase/partition wipes a disk" }
    }
    if (name === "dd") {
      const target = args.find((a) => a.startsWith("of="))
      if (target && /^of=\/dev\/(r?disk|sd|hd|nvme|mmcblk|xvd|vd)/.test(target)) {
        return { reason: "dd onto a raw disk device" }
      }
      return
    }
    if (["shutdown", "reboot", "halt", "poweroff"].includes(name)) return { reason: `${name} stops the machine` }
    if (name === "systemctl" && args.some((a) => ["poweroff", "reboot", "halt", "kexec"].includes(a))) {
      return { reason: "systemctl power action stops the machine" }
    }
    if (name === "init" && (args[0] === "0" || args[0] === "6")) return { reason: "init runlevel change stops the machine" }
    if (name === "git") return git(args)
    // Before the inbox block, so `gizzi inbox approve --trust-host` gets the trusted-host reason.
    const hosts = hostsVerdict(name, args)
    if (hosts) return hosts
    const inbox = inboxVerdict(name, args)
    if (inbox) return inbox
    const automations = automationsVerdict(name, args)
    if (automations) return automations
    const autonomy = autonomyVerdict(name, args)
    if (autonomy) return autonomy
    if (name === "security") {
      const sub = args.find((a) => !a.startsWith("-"))
      if (sub && ["find-generic-password", "find-internet-password", "dump-keychain"].includes(sub)) {
        return { reason: `security ${sub} reads keychain secrets` }
      }
    }
    return
  }

  const INBOX_REFUSAL = "the model never approves an inbox item; a person does that in /inbox or with `gizzi inbox approve` at their own terminal"
  const INBOX_VERBS = /^(approve|deny|resolve|dismiss)$/i
  const INBOX_URL = /\/api\/v1\/inbox\/[^/\s?#]+\/(approve|deny|resolve|dismiss)\b/i

  /** `gizzi inbox approve|deny <id>` and HTTP writes to the inbox's approve, deny and resolve routes. */
  function inboxVerdict(name: string, args: string[]): Verdict | undefined {
    if (name === "gizzi" || name === "gizzi-code") {
      // Options before the subcommand are skipped; `inbox` must be the first word, its verb the next.
      const rest = args.filter((a) => !a.startsWith("-"))
      if (rest[0] === "inbox" && INBOX_VERBS.test(rest[1] ?? "")) return { reason: `gizzi inbox ${rest[1]}: ${INBOX_REFUSAL}` }
      return
    }
    if (["curl", "wget", "http", "https", "xh", "xhs"].includes(name) || name === "fetch") {
      if (args.some((a) => INBOX_URL.test(a))) return { reason: `an inbox approve, deny or resolve request: ${INBOX_REFUSAL}` }
    }
    return
  }

  const AUTOMATIONS_REFUSAL =
    "the model never answers a review or starts a task from its shell; a person does that in the Allternit app, and the automation tool starts a task"
  const AUTOMATIONS_READS = /^(list|show|runs|watch|help)$/i
  const AUTOMATIONS_URL = /\/api\/v1\/(automation|account-automations)\b/i

  /** `gizzi automations` other than its reads, and HTTP writes to the task routes. */
  function automationsVerdict(name: string, args: string[]): Verdict | undefined {
    if (name === "gizzi" || name === "gizzi-code") {
      const rest = args.filter((a) => !a.startsWith("-"))
      if (rest[0] === "debug" && rest[1] === "recordings" && rest[2] === "verify")
        return { reason: "gizzi debug recordings verify: a replay does every step for real, so a person starts it at their own terminal" }
      const verb = rest[0] === "automations" ? rest[1] : undefined
      if (verb !== undefined && !AUTOMATIONS_READS.test(verb)) return { reason: `gizzi automations ${verb}: ${AUTOMATIONS_REFUSAL}` }
      return
    }
    if (!HTTP_CLIENTS.includes(name) || !args.some((a) => AUTOMATIONS_URL.test(a))) return
    if (httpWrites(name, args)) return { reason: `a change to a task: ${AUTOMATIONS_REFUSAL}` }
    return
  }

  const AUTONOMY_REFUSAL =
    "the model never changes the kernel autonomy level; a person does that in Control Center or with `gizzi kernel autonomy set` at their own terminal"
  const AUTONOMY_URL = /\/api\/v1\/kernel\/autonomy\b/i
  const WRITE_METHOD = /^(PUT|POST|PATCH|DELETE)$/i
  const HTTP_CLIENTS = ["curl", "wget", "http", "https", "xh", "xhs", "fetch"]

  /** `gizzi kernel autonomy set <level>` and HTTP writes to `/api/v1/kernel/autonomy`. Reads (`show`, a plain GET) pass. */
  function autonomyVerdict(name: string, args: string[]): Verdict | undefined {
    if (name === "gizzi" || name === "gizzi-code") {
      // A global option's value can sit before `kernel`, so look for the `kernel autonomy` pair anywhere.
      const rest = args.filter((a) => !a.startsWith("-"))
      const k = rest.findIndex((a, i) => a === "kernel" && rest[i + 1] === "autonomy")
      const verb = k >= 0 ? rest[k + 2] : undefined
      if (verb !== undefined && !/^(show|help)$/i.test(verb)) return { reason: `gizzi kernel autonomy ${verb}: ${AUTONOMY_REFUSAL}` }
      return
    }
    if (!HTTP_CLIENTS.includes(name) || !args.some((a) => AUTONOMY_URL.test(a))) return
    if (httpWrites(name, args)) return { reason: `a kernel autonomy change request: ${AUTONOMY_REFUSAL}` }
    return
  }

  const HOSTS_REFUSAL =
    "the model never changes trusted hosts; a person does that on an approval card or with `gizzi kernel hosts` at their own terminal"
  const HOSTS_URL = /\/api\/v1\/kernel\/trusted-hosts\b/i

  /**
   * `gizzi kernel hosts <verb>` other than list, show or help (so `remove` and any later write),
   * `gizzi inbox approve --trust-host`, and HTTP writes (POST, DELETE) to `/api/v1/kernel/trusted-hosts`.
   * Reads pass: `gizzi kernel hosts [list|show] [--json]` and a plain GET.
   */
  function hostsVerdict(name: string, args: string[]): Verdict | undefined {
    if (name === "gizzi" || name === "gizzi-code") {
      const rest = args.filter((a) => !a.startsWith("-"))
      const k = rest.findIndex((a, i) => a === "kernel" && rest[i + 1] === "hosts")
      const verb = k >= 0 ? rest[k + 2] : undefined
      if (verb !== undefined && !/^(list|show|help)$/i.test(verb)) return { reason: `gizzi kernel hosts ${verb}: ${HOSTS_REFUSAL}` }
      const trust = args.some((a) => /^--trust-?host(=|$)/i.test(a))
      if (trust && rest[0] === "inbox" && /^approve$/i.test(rest[1] ?? "")) return { reason: `gizzi inbox approve --trust-host: ${HOSTS_REFUSAL}` }
      return
    }
    if (!HTTP_CLIENTS.includes(name) || !args.some((a) => HOSTS_URL.test(a))) return
    if (httpWrites(name, args)) return { reason: `a trusted hosts change request: ${HOSTS_REFUSAL}` }
    return
  }

  /** Whether an HTTP client call sends anything but a GET/HEAD. Unclear forms count as a write. */
  function httpWrites(name: string, args: string[]): boolean {
    for (let i = 0; i < args.length; i++) {
      const a = args[i]
      if (WRITE_METHOD.test(a)) return true
      const method = /^(?:-X|--request|--method)(?:=)?(.*)$/.exec(a)
      if (method) {
        const value = method[1] || args[i + 1] || ""
        if (!/^(GET|HEAD)$/i.test(value)) return true
        continue
      }
      if (/^--(data(-\w+)?|json|upload-file|form(-string)?|post-data|post-file|body-data|body-file)(=|$)/.test(a)) return true
      if (name === "curl" && /^-[a-zA-Z]*[dTF]/.test(a) && !a.startsWith("--")) return true
      // httpie / xh request items: `level=full`, `level:=...`, `@file`.
      if (name !== "curl" && name !== "wget" && (/^[A-Za-z_][\w.-]*:?=/.test(a) || a.startsWith("@"))) return true
    }
    return false
  }

  function rm(args: string[], home: string): Verdict | undefined {
    let recursive = false
    const targets: string[] = []
    let flagsDone = false
    for (const a of args) {
      if (!flagsDone && a === "--") {
        flagsDone = true
        continue
      }
      if (!flagsDone && a.startsWith("--")) {
        if (a === "--recursive") recursive = true
        continue
      }
      if (!flagsDone && a.startsWith("-") && a.length > 1) {
        if (/[rR]/.test(a.slice(1))) recursive = true
        continue
      }
      targets.push(a)
    }
    if (!recursive) return
    for (const t of targets) {
      if (isCatastrophicTarget(t, home)) return { reason: `recursive rm of ${t}` }
    }
    return
  }

  function isCatastrophicTarget(target: string, home: string): boolean {
    const bareHome = home.replace(/\/+$/, "")
    let t = target.replace(/^\$\{HOME\}/, "$HOME").replace(/^\$HOME(?=\/|$)/, "~")
    if (bareHome.length > 1 && (t === bareHome || t.startsWith(bareHome + "/"))) t = "~" + t.slice(bareHome.length)
    // Normalize "//", "/./", "/..", then strip trailing "/" and "/*" so "/",
    // "//", "/*", "/tmp/..", "~/", "~/*" and "~/." all read as their root.
    if (t.startsWith("/")) t = path.posix.normalize(t)
    else if (t === "~" || t.startsWith("~/")) t = "~" + path.posix.normalize("/" + t.slice(2)).replace(/^\/$/, "")
    while (t.length > 1 && (t.endsWith("/") || t.endsWith("/*"))) t = t.slice(0, t.endsWith("/*") ? -2 : -1) || "/"
    return t === "/" || t === "~"
  }

  function escape(s: string): string {
    return s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
  }

  /** Global git options that take a value (the value is a separate word). */
  const GIT_VALUE_OPTS = new Set(["-C", "-c", "--git-dir", "--work-tree", "--namespace", "--exec-path", "--config-env"])

  function git(args: string[]): Verdict | undefined {
    let k = 0
    while (k < args.length && args[k].startsWith("-")) {
      k += GIT_VALUE_OPTS.has(args[k]) ? 2 : 1
    }
    if (args[k] !== "push") return
    const rest = args.slice(k + 1)
    let force = false
    let mirrorOrAll = false
    let del = false
    const positional: string[] = []
    const PUSH_VALUE_OPTS = new Set(["--repo", "--receive-pack", "--exec", "-o", "--push-option", "--signed"])
    for (let j = 0; j < rest.length; j++) {
      const a = rest[j]
      if (a === "--") {
        positional.push(...rest.slice(j + 1))
        break
      }
      if (a.startsWith("--")) {
        if (a === "--force" || a.startsWith("--force-with-lease") || a === "--force-if-includes") force = true
        else if (a === "--mirror") {
          force = true
          mirrorOrAll = true
        } else if (a === "--all" || a === "--branches") mirrorOrAll = true
        else if (a === "--delete") del = true
        else if (PUSH_VALUE_OPTS.has(a)) j++
        continue
      }
      if (a.startsWith("-") && a.length > 1) {
        if (a.slice(1).includes("f")) force = true
        if (a.slice(1).includes("d")) del = true
        if (a === "-o") j++
        continue
      }
      positional.push(a)
    }
    const refspecs = positional.slice(1)
    for (const spec of refspecs) {
      const plus = spec.startsWith("+")
      const body = plus ? spec.slice(1) : spec
      const colon = body.lastIndexOf(":")
      const dst = (colon >= 0 ? body.slice(colon + 1) : body).replace(/^refs\/heads\//, "")
      // HEAD / @ is whatever is checked out — possibly main.
      if ((force || plus) && (dst === "HEAD" || dst === "@")) {
        return { reason: "force push of HEAD may target main/master — name the branch explicitly" }
      }
      const protectedBranch = dst === "main" || dst === "master"
      if (!protectedBranch) continue
      if (force || plus) return { reason: `force push to ${dst}` }
      if (del || (colon === 0 && !plus)) return { reason: `deleting ${dst} on the remote` }
    }
    if (force && mirrorOrAll) return { reason: "force push of every branch (--mirror/--all) includes main/master" }
    if (force && refspecs.length === 0) {
      return { reason: "force push without a named branch may target main/master — name the branch explicitly" }
    }
    return
  }
}
