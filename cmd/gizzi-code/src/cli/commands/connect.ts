import { Auth } from "@/runtime/integrations/auth"
import { cmd } from "@/cli/commands/cmd"
import * as prompts from "@clack/prompts"
import { UI } from "@/cli/ui"
import { ModelsDev } from "@/runtime/providers/adapters/models"
import { map, pipe, sortBy, values } from "remeda"
import path from "path"
import os from "os"
import { Config } from "@/runtime/context/config/config"
import { Global } from "@/runtime/context/global"
import { Plugin } from "@/runtime/integrations/plugin"
import { Instance } from "@/runtime/context/project/instance"
import type { Hooks } from "@allternit/plugin"

type PluginAuth = NonNullable<Hooks["auth"]>

// TODO(types): the plugin SDK's declared AuthMethod is {id, name, type} only,
// but auth plugins provide label/prompts/authorize at runtime — see
// src/runtime/integrations/plugin/codex.ts (`as unknown as Hooks["auth"]`) and
// src/runtime/providers/provider.ts RuntimeAuthLoader for the same mismatch.
type AuthPrompt = {
  key: string
  message: string
  type?: "text" | "select"
  options?: Array<{ label: string; value: string }>
  placeholder?: string
  condition?: (inputs: Record<string, string>) => boolean
  validate?: (value: string) => string | undefined
}

type AuthCallbackResult =
  | {
      type: "success"
      provider?: string
      refresh?: string
      access?: string
      expires?: number
      key?: string
      [extra: string]: unknown
    }
  | { type: "failed" }

type RuntimeAuthMethodBase = {
  label: string
  prompts?: AuthPrompt[]
}

type RuntimeAuthMethod =
  | (RuntimeAuthMethodBase & {
      type: "oauth"
      authorize?: (inputs: Record<string, string>) => Promise<{
        url?: string
        instructions?: string
        method: "auto" | "code"
        callback: (code?: string) => Promise<AuthCallbackResult>
      }>
    })
  | (RuntimeAuthMethodBase & {
      type: "api" | "api_key"
      // api: authorize completes the login and returns the result directly
      authorize?: (inputs: Record<string, string>) => Promise<AuthCallbackResult>
    })

type RuntimePluginAuth = Omit<PluginAuth, "methods"> & { methods?: RuntimeAuthMethod[] }

/**
 * Handle plugin-based authentication flow.
 * Returns true if auth was handled, false if it should fall through to default handling.
 */
async function handlePluginAuth(plugin: { auth: RuntimePluginAuth }, provider: string): Promise<boolean> {
  let index = 0
  if (plugin.auth.methods.length > 1) {
    const method = await prompts.select({
      message: "Login method",
      options: [
        ...plugin.auth.methods.map((x, index) => ({
          label: x.label,
          value: index.toString(),
        })),
      ],
    })
    if (prompts.isCancel(method)) throw new UI.CancelledError()
    index = parseInt(method)
  }
  const method = plugin.auth.methods[index]

  // Handle prompts for all auth types
  await Bun.sleep(10)
  const inputs: Record<string, string> = {}
  if (method.prompts) {
    for (const prompt of method.prompts) {
      if (prompt.condition && !prompt.condition(inputs)) {
        continue
      }
      if (prompt.type === "select") {
        const value = await prompts.select({
          message: prompt.message,
          options: prompt.options,
        })
        if (prompts.isCancel(value)) throw new UI.CancelledError()
        inputs[prompt.key] = value
      } else {
        const value = await prompts.text({
          message: prompt.message,
          placeholder: prompt.placeholder,
          validate: prompt.validate ? (v) => prompt.validate!(v ?? "") : undefined,
        })
        if (prompts.isCancel(value)) throw new UI.CancelledError()
        inputs[prompt.key] = value
      }
    }
  }

  if (method.type === "oauth") {
    const authorize = await method.authorize(inputs)

    if (authorize.url) {
      prompts.log.info("Go to: " + authorize.url)
    }

    if (authorize.method === "auto") {
      if (authorize.instructions) {
        prompts.log.info(authorize.instructions)
      }
      const spinner = prompts.spinner()
      spinner.start("Waiting for authorization...")
      const result = await authorize.callback()
      if (result.type === "failed") {
        spinner.stop("Failed to authorize", 1)
      }
      if (result.type === "success") {
        const saveProvider = result.provider ?? provider
        if ("refresh" in result) {
          const { type: _, provider: __, refresh, access, expires, ...extraFields } = result
          await Auth.set(saveProvider, {
            type: "oauth",
            refresh,
            access,
            expires,
            ...extraFields,
          })
        }
        if ("key" in result) {
          await Auth.set(saveProvider, {
            type: "api",
            key: result.key,
          })
        }
        spinner.stop("Login successful")
      }
    }

    if (authorize.method === "code") {
      const code = await prompts.text({
        message: "Paste the authorization code here: ",
        validate: (x) => (x && x.length > 0 ? undefined : "Required"),
      })
      if (prompts.isCancel(code)) throw new UI.CancelledError()
      const result = await authorize.callback(code)
      if (result.type === "failed") {
        prompts.log.error("Failed to authorize")
      }
      if (result.type === "success") {
        const saveProvider = result.provider ?? provider
        if ("refresh" in result) {
          const { type: _, provider: __, refresh, access, expires, ...extraFields } = result
          await Auth.set(saveProvider, {
            type: "oauth",
            refresh,
            access,
            expires,
            ...extraFields,
          })
        }
        if ("key" in result) {
          await Auth.set(saveProvider, {
            type: "api",
            key: result.key,
          })
        }
        prompts.log.success("Login successful")
      }
    }

    prompts.outro("Done")
    return true
  }

  if (method.type === "api") {
    if (method.authorize) {
      const result = await method.authorize(inputs)
      if (result.type === "failed") {
        prompts.log.error("Failed to authorize")
      }
      if (result.type === "success") {
        const saveProvider = result.provider ?? provider
        await Auth.set(saveProvider, {
          type: "api",
          key: result.key,
        })
        prompts.log.success("Login successful")
      }
      prompts.outro("Done")
      return true
    }
  }

  return false
}

/**
 * Build a deduplicated list of plugin-registered auth providers that are not
 * already present in models.dev, respecting enabled/disabled provider lists.
 * Pure function with no side effects; safe to test without mocking.
 */
export function resolvePluginProviders(input: {
  hooks: Hooks[]
  existingProviders: Record<string, unknown>
  disabled: Set<string>
  enabled?: Set<string>
  providerNames: Record<string, string | undefined>
}): Array<{ id: string; name: string }> {
  const seen = new Set<string>()
  const result: Array<{ id: string; name: string }> = []

  for (const hook of input.hooks) {
    if (!hook.auth) continue
    const id = hook.auth.provider
    if (seen.has(id)) continue
    seen.add(id)
    if (Object.hasOwn(input.existingProviders, id)) continue
    if (input.disabled.has(id)) continue
    if (input.enabled && !input.enabled.has(id)) continue
    result.push({
      id,
      name: input.providerNames[id] ?? id,
    })
  }

  return result
}

/**
 * `gizzi connect` lists every connection with the four status words;
 * `gizzi connect <id>` runs that row's way to connect; `--disconnect` (or
 * `gizzi connect disconnect <id>`) removes it; `gizzi connect status <id>`
 * prints one row. `chatgpt` signs in on this computer (Sign in with ChatGPT);
 * with `--json` it prints JSON lines for Desktop's runtime to drive.
 * The old provider-credential subcommands (list, login, logout) stay.
 */
export const ConnectCommand = cmd({
  command: "connect [id] [target]",
  describe: "connect brains, computers, phones, tools and apps",
  builder: (yargs) =>
    yargs
      .command(AuthListCommand)
      .command(AuthLoginCommand)
      .command(AuthLogoutCommand)
      .positional("id", { describe: "what to connect, e.g. claude, chatgpt, anthropic-key, slack; or status / disconnect / more", type: "string" })
      .positional("target", { describe: "with status or disconnect: the connection, e.g. chatgpt; with more: a group, e.g. apps", type: "string" })
      .option("disconnect", { type: "boolean", describe: "remove this connection" })
      .option("search", { type: "string", describe: "with `more`: narrow the list, e.g. --search air" })
      .option("status", { type: "string", choices: ["connected", "needs"], describe: "list only connections that are connected or need you" })
      .option("json", { type: "boolean", describe: "print JSON (rows, or JSON lines for chatgpt sign-in)" })
      .option("accept-disclosure", { type: "string", describe: "chatgpt --json: the disclosure version the person accepted in the app" })
      .option("open", { type: "boolean", describe: "chatgpt: open the sign-in page in the browser (default: on, off with --json)" })
      .example("gizzi connect", "list every connection")
      .example("gizzi connect free-key", "check a personal free key and review provider limits")
      .example("gizzi connect more apps --search air", "browse the live catalog of more connections")
      .example("gizzi connect --status needs", "list only the connections that need you")
      .example("gizzi connect claude", "connect your Claude plan (shows the disclosure first)")
      .example("gizzi connect chatgpt", "sign in with ChatGPT on this computer")
      .example("gizzi connect status chatgpt --json", "the ChatGPT sign-in state as JSON")
      .example("gizzi connect disconnect chatgpt", "sign out of ChatGPT and delete the sign-in"),
  async handler(args) {
    const { runConnect } = await import("@/cli/commands/connect-flow")
    await runConnect({
      id: args.id as string | undefined,
      target: args.target as string | undefined,
      disconnect: !!args.disconnect,
      json: !!args.json,
      acceptDisclosure: args.acceptDisclosure as string | undefined,
      open: args.open as boolean | undefined,
      search: args.search as string | undefined,
      status: args.status as string | undefined,
    })
  },
})

export const AuthListCommand = cmd({
  command: "list",
  aliases: ["ls"],
  describe: "list providers",
  async handler() {
    UI.empty()
    const authPath = path.join(Global.Path.data, "auth.json")
    const homedir = os.homedir()
    const displayPath = authPath.startsWith(homedir) ? authPath.replace(homedir, "~") : authPath
    prompts.intro(`Credentials ${UI.Style.TEXT_DIM}${displayPath}`)
    const results = Object.entries(await Auth.all())
    const database = await ModelsDev.get()

    for (const [providerID, result] of results) {
      const name = database[providerID]?.name || providerID
      prompts.log.info(`${name} ${UI.Style.TEXT_DIM}${result.type}`)
    }

    prompts.outro(`${results.length} credentials`)

    // Environment variables section
    const activeEnvVars: Array<{ provider: string; envVar: string }> = []

    for (const [providerID, provider] of Object.entries(database)) {
      for (const envVar of provider.env) {
        if (process.env[envVar]) {
          activeEnvVars.push({
            provider: provider.name || providerID,
            envVar,
          })
        }
      }
    }

    if (activeEnvVars.length > 0) {
      UI.empty()
      prompts.intro("Environment")

      for (const { provider, envVar } of activeEnvVars) {
        prompts.log.info(`${provider} ${UI.Style.TEXT_DIM}${envVar}`)
      }

      prompts.outro(`${activeEnvVars.length} environment variable` + (activeEnvVars.length === 1 ? "" : "s"))
    }
  },
})

export const AuthLoginCommand = cmd({
  command: "login [url]",
  describe: "log in to a provider",
  builder: (yargs) =>
    yargs.positional("url", {
      describe: "gizzi auth provider",
      type: "string",
    }),
  async handler(args) {
    await Instance.provide({
      directory: process.cwd(),
      async fn() {
        UI.empty()
        prompts.intro("Add credential")
        if (args.url) {
          const wellknown = await fetch(`${args.url}/.well-known/gizzi`).then((x) => x.json() as any)
          prompts.log.info(`Running \`${wellknown.auth.command.join(" ")}\``)
          const proc = Bun.spawn({
            cmd: wellknown.auth.command,
            stdout: "pipe",
          })
          const exit = await proc.exited
          if (exit !== 0) {
            prompts.log.error("Failed")
            prompts.outro("Done")
            return
          }
          const token = await new Response(proc.stdout).text()
          await Auth.set(args.url, {
            type: "wellknown",
            key: wellknown.auth.env,
            token: token.trim(),
          })
          prompts.log.success("Logged into " + args.url)
          prompts.outro("Done")
          return
        }
        await ModelsDev.refresh().catch(() => {})

        const config = await Config.get()

        const disabled = new Set(config.disabled_providers ?? [])
        const enabled = config.enabled_providers ? new Set(config.enabled_providers) : undefined

        const providers = await ModelsDev.get().then((x) => {
          const filtered: Record<string, (typeof x)[string]> = {}
          for (const [key, value] of Object.entries(x)) {
            if (key === "vercel") continue
            if ((enabled ? enabled.has(key) : true) && !disabled.has(key)) {
              filtered[key] = value
            }
          }
          return filtered
        })

        const priority: Record<string, number> = {
          gizzi: 0,
          allternit: 1,
          openai: 2,
          google: 3,
          openrouter: 4,
          alibaba: 5,
          moonshotai: 6,
          gizziio: 7,
        }
        const pluginProviders = resolvePluginProviders({
          hooks: await Plugin.list(),
          existingProviders: providers,
          disabled,
          enabled,
          providerNames: Object.fromEntries(Object.entries(config.provider ?? {}).map(([id, p]) => [id, p.name])),
        })
        let provider = await prompts.autocomplete({
          message: "Select provider",
          maxItems: 8,
          options: [
            ...pipe(
              providers,
              values(),
              sortBy(
                (x) => priority[x.id] ?? 99,
                (x) => x.name ?? x.id,
              ),
              map((x) => ({
                label: x.name,
                value: x.id,
                hint: {
                  gizzi: "recommended",
                  allternit: "Allternit API key",
                  openai: "ChatGPT Plus/Pro or API key",
                  alibaba: "Qwen models",
                  moonshotai: "Kimi models",
                  gizziio: "legacy gizziio models",
                }[x.id],
              })),
            ),
            ...pluginProviders.map((x) => ({
              label: x.name,
              value: x.id,
              hint: "plugin",
            })),
            {
              value: "other",
              label: "Other",
            },
          ],
        })

        if (prompts.isCancel(provider)) throw new UI.CancelledError()

        const plugin = await Plugin.list().then((x) => x.findLast((x) => x.auth?.provider === provider))
        if (plugin && plugin.auth) {
          const handled = await handlePluginAuth({ auth: plugin.auth as unknown as RuntimePluginAuth }, provider)
          if (handled) return
        }

        if (provider === "other") {
          provider = await prompts.text({
            message: "Enter provider id",
            validate: (x) => (x && x.match(/^[0-9a-z-]+$/) ? undefined : "a-z, 0-9 and hyphens only"),
          })
          if (prompts.isCancel(provider)) throw new UI.CancelledError()
          provider = provider.replace(/^@ai-sdk\//, "")
          if (prompts.isCancel(provider)) throw new UI.CancelledError()

          // Check if a plugin provides auth for this custom provider
          const customPlugin = await Plugin.list().then((x) => x.findLast((x) => x.auth?.provider === provider))
          if (customPlugin && customPlugin.auth) {
            const handled = await handlePluginAuth({ auth: customPlugin.auth as unknown as RuntimePluginAuth }, provider)
            if (handled) return
          }

          prompts.log.warn(
            `This only stores a credential for ${provider} - you will need configure it in gizzi.json, check the docs for examples.`,
          )
        }

        if (provider === "amazon-bedrock") {
          prompts.log.info(
            "Amazon Bedrock authentication priority:\n" +
              "  1. Bearer token (AWS_BEARER_TOKEN_BEDROCK or /connect)\n" +
              "  2. AWS credential chain (profile, access keys, IAM roles, EKS IRSA)\n\n" +
              "Configure via gizzi.json options (profile, region, endpoint) or\n" +
              "AWS environment variables (AWS_PROFILE, AWS_REGION, AWS_ACCESS_KEY_ID, AWS_WEB_IDENTITY_TOKEN_FILE).",
          )
        }

        if (provider === "gizzi" || provider === "gizziio") {
          prompts.log.info("Create an API key at https://platform.allternit.com/api-keys")
        }

        if (provider === "alibaba") {
          prompts.log.info("Get your API key from Alibaba Cloud: https://dashscope.aliyun.com")
        }

        if (provider === "moonshotai") {
          prompts.log.info("Get your API key from Moonshot AI: https://platform.moonshot.cn")
        }

        if (["cloudflare", "cloudflare-ai-gateway"].includes(provider)) {
          prompts.log.info(
            "Cloudflare AI Gateway can be configured with CLOUDFLARE_GATEWAY_ID, CLOUDFLARE_ACCOUNT_ID, and CLOUDFLARE_API_TOKEN environment variables. Read more: https://docs.gizziio.com",
          )
        }

        const key = await prompts.password({
          message: "Enter your API key",
          validate: (x) => (x && x.length > 0 ? undefined : "Required"),
        })
        if (prompts.isCancel(key)) throw new UI.CancelledError()
        await Auth.set(provider, {
          type: "api",
          key,
        })

        prompts.outro("Done")
      },
    })
  },
})

export const AuthLogoutCommand = cmd({
  command: "logout",
  describe: "log out from a configured provider",
  async handler() {
    UI.empty()
    const credentials = await Auth.all().then((x) => Object.entries(x))
    prompts.intro("Remove credential")
    if (credentials.length === 0) {
      prompts.log.error("No credentials found")
      return
    }
    const database = await ModelsDev.get()
    const providerID = await prompts.select({
      message: "Select provider",
      options: credentials.map(([key, value]) => ({
        label: (database[key]?.name || key) + UI.Style.TEXT_DIM + " (" + value.type + ")",
        value: key,
      })),
    })
    if (prompts.isCancel(providerID)) throw new UI.CancelledError()
    await Auth.remove(providerID)
    prompts.outro("Logout successful")
  },
})
