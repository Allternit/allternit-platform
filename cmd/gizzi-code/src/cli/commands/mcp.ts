import { cmd } from "@/cli/commands/cmd"
import { Client, StreamableHTTPClientTransport, UnauthorizedError } from "@modelcontextprotocol/client"
import * as prompts from "@clack/prompts"
import { UI } from "@/cli/ui"
import { MCP } from "@/runtime/tools/mcp"
import { McpAuth } from "@/runtime/tools/mcp/auth"
import { McpOAuthProvider } from "@/runtime/tools/mcp/oauth-provider"
import { Config } from "@/runtime/context/config/config"
import { Instance } from "@/runtime/context/project/instance"
import { Installation } from "@/shared/installation"
import path from "path"
import z from "zod/v4"
import { Global } from "@/runtime/context/global"
import { modify, applyEdits } from "jsonc-parser"
import { Filesystem } from "@/shared/util/filesystem"
import { Bus } from "@/shared/bus"
import { bootstrap } from "@/cli/bootstrap"
import { EventsListener, defaultEventsFile, readWatches } from "@/runtime/services/mcp/events-listener"
import { fetchTemplates, templateLines, watchLine } from "@/runtime/services/mcp/events-view"

function getAuthStatusIcon(status: MCP.AuthStatus): string {
  switch (status) {
    case "authenticated":
      return "✓"
    case "expired":
      return "⚠"
    case "not_authenticated":
      return "✗"
  }
}

function getAuthStatusText(status: MCP.AuthStatus): string {
  switch (status) {
    case "authenticated":
      return "authenticated"
    case "expired":
      return "expired"
    case "not_authenticated":
      return "not authenticated"
  }
}

type McpEntry = NonNullable<Config.Info["mcp"]>[string]

type McpConfigured = Config.Mcp
function isMcpConfigured(config: McpEntry): config is McpConfigured {
  return typeof config === "object" && config !== null && "type" in config
}

type McpRemote = Extract<McpConfigured, { type: "remote" }>
function isMcpRemote(config: McpEntry): config is McpRemote {
  return isMcpConfigured(config) && config.type === "remote"
}

export const McpCommand = cmd({
  command: "mcp",
  describe: "manage MCP (Model Context Protocol) servers",
  builder: (yargs) =>
    yargs
      .command(McpAddCommand)
      .command(McpRemoveCommand)
      .command(McpListCommand)
      .command(McpAuthCommand)
      .command(McpLogoutCommand)
      .command(McpDebugCommand)
      .command(McpEventsCommand)
      .demandCommand(),
  async handler() {},
})

export const McpListCommand = cmd({
  command: "list",
  aliases: ["ls"],
  describe: "list MCP servers and their status",
  async handler() {
    await bootstrap(process.cwd(), async () => {
        UI.empty()
        prompts.intro("MCP Servers")

        const config = await Config.get()
        const mcpServers = config.mcp ?? {}
        const statuses = await MCP.status()

        const servers = Object.entries(mcpServers).filter((entry): entry is [string, McpConfigured] =>
          isMcpConfigured(entry[1]),
        )

        if (servers.length === 0) {
          prompts.log.warn("No MCP servers configured")
          prompts.outro("Add servers with: gizzi mcp add")
          return
        }

        for (const [name, serverConfig] of servers) {
          const status = statuses[name]
          const hasOAuth = isMcpRemote(serverConfig) && !!serverConfig.oauth
          const hasStoredTokens = await MCP.hasStoredTokens(name)

          let statusIcon: string
          let statusText: string
          let hint = ""

          if (!status) {
            statusIcon = "○"
            statusText = "not initialized"
          } else if (status.status === "connected") {
            statusIcon = "✓"
            statusText = "connected"
            // Which MCP era the server speaks: 2026-07-28 (stateless) or a 2025-era session.
            if (status.protocolVersion) {
              statusText += ` · ${status.era === "modern" ? "" : "legacy "}${status.protocolVersion}`
            }
            if (hasOAuth && hasStoredTokens) {
              hint = " (OAuth)"
            }
          } else if (status.status === "disabled") {
            statusIcon = "○"
            statusText = "disabled"
          } else if (status.status === "needs_auth") {
            statusIcon = "⚠"
            statusText = "needs authentication"
          } else if (status.status === "needs_client_registration") {
            statusIcon = "✗"
            statusText = "needs client registration"
            hint = "\n    " + status.error
          } else {
            statusIcon = "✗"
            statusText = "failed"
            hint = "\n    " + status.error
          }

          const typeHint = serverConfig.type === "remote" ? serverConfig.url : serverConfig.command.join(" ")
          prompts.log.info(
            `${statusIcon} ${name} ${UI.Style.TEXT_DIM}${statusText}${hint}\n    ${UI.Style.TEXT_DIM}${typeHint}`,
          )
        }

        prompts.outro(`${servers.length} server(s)`)
    })
  },
})

export const McpAuthCommand = cmd({
  command: "auth [name]",
  describe: "authenticate with an OAuth-enabled MCP server",
  builder: (yargs) =>
    yargs
      .positional("name", {
        describe: "name of the MCP server",
        type: "string",
      })
      .command(McpAuthListCommand),
  async handler(args) {
    await bootstrap(process.cwd(), async () => {
        UI.empty()
        prompts.intro("MCP OAuth Authentication")

        const config = await Config.get()
        const mcpServers = config.mcp ?? {}

        // Get OAuth-capable servers (remote servers with oauth not explicitly disabled)
        const oauthServers = Object.entries(mcpServers).filter(
          (entry): entry is [string, McpRemote] => isMcpRemote(entry[1]) && entry[1].oauth !== false,
        )

        if (oauthServers.length === 0) {
          prompts.log.warn("No OAuth-capable MCP servers configured")
          prompts.log.info("Remote MCP servers support OAuth by default. Add a remote server in gizzi.json:")
          prompts.log.info(`
  "mcp": {
    "my-server": {
      "type": "remote",
      "url": "https://example.com/mcp"
    }
  }`)
          prompts.outro("Done")
          return
        }

        let serverName = args.name
        if (!serverName) {
          // Build options with auth status
          const options = await Promise.all(
            oauthServers.map(async ([name, cfg]) => {
              const authStatus = await MCP.getAuthStatus(name)
              const icon = getAuthStatusIcon(authStatus)
              const statusText = getAuthStatusText(authStatus)
              const url = cfg.url
              return {
                label: `${icon} ${name} (${statusText})`,
                value: name,
                hint: url,
              }
            }),
          )

          const selected = await prompts.select({
            message: "Select MCP server to authenticate",
            options,
          })
          if (prompts.isCancel(selected)) throw new UI.CancelledError()
          serverName = selected
        }

        const serverConfig = mcpServers[serverName]
        if (!serverConfig) {
          prompts.log.error(`MCP server not found: ${serverName}`)
          prompts.outro("Done")
          return
        }

        if (!isMcpRemote(serverConfig) || serverConfig.oauth === false) {
          prompts.log.error(`MCP server ${serverName} is not an OAuth-capable remote server`)
          prompts.outro("Done")
          return
        }

        // Check if already authenticated
        const authStatus = await MCP.getAuthStatus(serverName)
        if (authStatus === "authenticated") {
          const confirm = await prompts.confirm({
            message: `${serverName} already has valid credentials. Re-authenticate?`,
          })
          if (prompts.isCancel(confirm) || !confirm) {
            prompts.outro("Cancelled")
            return
          }
        } else if (authStatus === "expired") {
          prompts.log.warn(`${serverName} has expired credentials. Re-authenticating...`)
        }

        const spinner = prompts.spinner()
        spinner.start("Starting OAuth flow...")

        // Subscribe to browser open failure events to show URL for manual opening
        const unsubscribe = Bus.subscribe(MCP.BrowserOpenFailed, (evt) => {
          if (evt.properties.mcpName === serverName) {
            spinner.stop("Could not open browser automatically")
            prompts.log.warn("Please open this URL in your browser to authenticate:")
            prompts.log.info(evt.properties.url)
            spinner.start("Waiting for authorization...")
          }
        })

        try {
          const status = await MCP.authenticate(serverName)

          if (status.status === "connected") {
            spinner.stop("Authentication successful!")
          } else if (status.status === "needs_client_registration") {
            spinner.stop("Authentication failed", 1)
            prompts.log.error(status.error)
            prompts.log.info("Add clientId to your MCP server config:")
            prompts.log.info(`
  "mcp": {
    "${serverName}": {
      "type": "remote",
      "url": "${serverConfig.url}",
      "oauth": {
        "clientId": "your-client-id",
        "clientSecret": "your-client-secret"
      }
    }
  }`)
          } else if (status.status === "failed") {
            spinner.stop("Authentication failed", 1)
            prompts.log.error(status.error)
          } else {
            spinner.stop("Unexpected status: " + status.status, 1)
          }
        } catch (error) {
          spinner.stop("Authentication failed", 1)
          prompts.log.error(error instanceof Error ? error.message : String(error))
        } finally {
          unsubscribe()
        }

        prompts.outro("Done")
    })
  },
})

export const McpAuthListCommand = cmd({
  command: "list",
  aliases: ["ls"],
  describe: "list OAuth-capable MCP servers and their auth status",
  async handler() {
    await bootstrap(process.cwd(), async () => {
        UI.empty()
        prompts.intro("MCP OAuth Status")

        const config = await Config.get()
        const mcpServers = config.mcp ?? {}

        // Get OAuth-capable servers
        const oauthServers = Object.entries(mcpServers).filter(
          (entry): entry is [string, McpRemote] => isMcpRemote(entry[1]) && entry[1].oauth !== false,
        )

        if (oauthServers.length === 0) {
          prompts.log.warn("No OAuth-capable MCP servers configured")
          prompts.outro("Done")
          return
        }

        for (const [name, serverConfig] of oauthServers) {
          const authStatus = await MCP.getAuthStatus(name)
          const icon = getAuthStatusIcon(authStatus)
          const statusText = getAuthStatusText(authStatus)
          const url = serverConfig.url

          prompts.log.info(`${icon} ${name} ${UI.Style.TEXT_DIM}${statusText}\n    ${UI.Style.TEXT_DIM}${url}`)
        }

        prompts.outro(`${oauthServers.length} OAuth-capable server(s)`)
    })
  },
})

export const McpLogoutCommand = cmd({
  command: "logout [name]",
  describe: "remove OAuth credentials for an MCP server",
  builder: (yargs) =>
    yargs.positional("name", {
      describe: "name of the MCP server",
      type: "string",
    }),
  async handler(args) {
    await bootstrap(process.cwd(), async () => {
        UI.empty()
        prompts.intro("MCP OAuth Logout")

        const authPath = path.join(Global.Path.data, "mcp-auth.json")
        const credentials = await McpAuth.all()
        const serverNames = Object.keys(credentials)

        if (serverNames.length === 0) {
          prompts.log.warn("No MCP OAuth credentials stored")
          prompts.outro("Done")
          return
        }

        let serverName = args.name
        if (!serverName) {
          const selected = await prompts.select({
            message: "Select MCP server to logout",
            options: serverNames.map((name) => {
              const entry = credentials[name]
              const hasTokens = !!entry.tokens
              const hasClient = !!entry.clientInfo
              let hint = ""
              if (hasTokens && hasClient) hint = "tokens + client"
              else if (hasTokens) hint = "tokens"
              else if (hasClient) hint = "client registration"
              return {
                label: name,
                value: name,
                hint,
              }
            }),
          })
          if (prompts.isCancel(selected)) throw new UI.CancelledError()
          serverName = selected
        }

        if (!credentials[serverName]) {
          prompts.log.error(`No credentials found for: ${serverName}`)
          prompts.outro("Done")
          return
        }

        await MCP.removeAuth(serverName)
        prompts.log.success(`Removed OAuth credentials for ${serverName}`)
        prompts.outro("Done")
    })
  },
})

async function resolveConfigPath(baseDir: string, global = false) {
  // Check for existing config files (prefer .jsonc over .json, check .gizzi/ subdirectory too)
  const candidates = [path.join(baseDir, "gizzi.json"), path.join(baseDir, "gizzi.jsonc")]

  if (!global) {
    candidates.push(path.join(baseDir, ".gizzi", "gizzi.json"), path.join(baseDir, ".gizzi", "gizzi.jsonc"))
  }

  for (const candidate of candidates) {
    if (await Filesystem.exists(candidate)) {
      return candidate
    }
  }

  // Default to gizzi.json if none exist
  return candidates[0]
}

async function addMcpToConfig(name: string, mcpConfig: Config.Mcp, configPath: string) {
  let text = "{}"
  if (await Filesystem.exists(configPath)) {
    text = await Filesystem.readText(configPath)
  }

  // Use jsonc-parser to modify while preserving comments
  const edits = modify(text, ["mcp", name], mcpConfig, {
    formattingOptions: { tabSize: 2, insertSpaces: true },
  })
  const result = applyEdits(text, edits)

  await Filesystem.write(configPath, result)

  return configPath
}

export const McpAddCommand = cmd({
  command: "add [name] [url]",
  describe: "add an MCP server (gizzi mcp add <name> <url> adds a remote server directly)",
  builder: (yargs) =>
    yargs
      .positional("name", { type: "string", describe: "server name" })
      .positional("url", { type: "string", describe: "remote server URL" })
      .option("project", { type: "boolean", default: false, describe: "save to the project config instead of the global one" }),
  async handler(args) {
    if (args.name && args.url) {
      await bootstrap(process.cwd(), async () => {
        if (!URL.canParse(args.url!)) {
          UI.error(`Invalid URL: ${args.url}`)
          process.exitCode = 1
          return
        }
        const configPath = args.project
          ? await resolveConfigPath(Instance.worktree)
          : await resolveConfigPath(Global.Path.config, true)
        // A 401 on an unauthenticated probe means the server wants OAuth.
        let needsOAuth = false
        try {
          const res = await fetch(args.url!, {
            method: "POST",
            headers: { "content-type": "application/json", accept: "application/json, text/event-stream" },
            body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "ping" }),
            signal: AbortSignal.timeout(5000),
          })
          needsOAuth = res.status === 401
        } catch {}
        const mcpConfig: Config.Mcp = needsOAuth
          ? { type: "remote", url: args.url!, oauth: {} }
          : { type: "remote", url: args.url! }
        await addMcpToConfig(args.name!, mcpConfig, configPath)
        UI.println(`MCP server "${args.name}" added to ${configPath}`)
        if (needsOAuth) UI.println(`It needs sign-in: run gizzi mcp auth ${args.name}`)
      })
      return
    }
    await bootstrap(process.cwd(), async () => {
        UI.empty()
        prompts.intro("Add MCP server")

        const project = Instance.project

        // Resolve config paths eagerly for hints
        const [projectConfigPath, globalConfigPath] = await Promise.all([
          resolveConfigPath(Instance.worktree),
          resolveConfigPath(Global.Path.config, true),
        ])

        // Determine scope
        let configPath = globalConfigPath
        if (project.vcs === "git") {
          const scopeResult = await prompts.select({
            message: "Location",
            options: [
              {
                label: "Current project",
                value: projectConfigPath,
                hint: projectConfigPath,
              },
              {
                label: "Global",
                value: globalConfigPath,
                hint: globalConfigPath,
              },
            ],
          })
          if (prompts.isCancel(scopeResult)) throw new UI.CancelledError()
          configPath = scopeResult
        }

        const name = await prompts.text({
          message: "Enter MCP server name",
          validate: (x) => (x && x.length > 0 ? undefined : "Required"),
        })
        if (prompts.isCancel(name)) throw new UI.CancelledError()

        const type = await prompts.select({
          message: "Select MCP server type",
          options: [
            {
              label: "Local",
              value: "local",
              hint: "Run a local command",
            },
            {
              label: "Remote",
              value: "remote",
              hint: "Connect to a remote URL",
            },
          ],
        })
        if (prompts.isCancel(type)) throw new UI.CancelledError()

        if (type === "local") {
          const command = await prompts.text({
            message: "Enter command to run",
            placeholder: "e.g., gizzi x @modelcontextprotocol/server-filesystem",
            validate: (x) => (x && x.length > 0 ? undefined : "Required"),
          })
          if (prompts.isCancel(command)) throw new UI.CancelledError()

          const mcpConfig: Config.Mcp = {
            type: "local",
            command: command.split(" "),
          }

          await addMcpToConfig(name, mcpConfig, configPath)
          prompts.log.success(`MCP server "${name}" added to ${configPath}`)
          prompts.outro("MCP server added successfully")
          return
        }

        if (type === "remote") {
          const url = await prompts.text({
            message: "Enter MCP server URL",
            placeholder: "e.g., https://example.com/mcp",
            validate: (x) => {
              if (!x) return "Required"
              if (x.length === 0) return "Required"
              const isValid = URL.canParse(x)
              return isValid ? undefined : "Invalid URL"
            },
          })
          if (prompts.isCancel(url)) throw new UI.CancelledError()

          const useOAuth = await prompts.confirm({
            message: "Does this server require OAuth authentication?",
            initialValue: false,
          })
          if (prompts.isCancel(useOAuth)) throw new UI.CancelledError()

          let mcpConfig: Config.Mcp

          if (useOAuth) {
            const hasClientId = await prompts.confirm({
              message: "Do you have a pre-registered client ID?",
              initialValue: false,
            })
            if (prompts.isCancel(hasClientId)) throw new UI.CancelledError()

            if (hasClientId) {
              const clientId = await prompts.text({
                message: "Enter client ID",
                validate: (x) => (x && x.length > 0 ? undefined : "Required"),
              })
              if (prompts.isCancel(clientId)) throw new UI.CancelledError()

              const hasSecret = await prompts.confirm({
                message: "Do you have a client secret?",
                initialValue: false,
              })
              if (prompts.isCancel(hasSecret)) throw new UI.CancelledError()

              let clientSecret: string | undefined
              if (hasSecret) {
                const secret = await prompts.password({
                  message: "Enter client secret",
                })
                if (prompts.isCancel(secret)) throw new UI.CancelledError()
                clientSecret = secret
              }

              mcpConfig = {
                type: "remote",
                url,
                oauth: {
                  clientId,
                  ...(clientSecret && { clientSecret }),
                },
              }
            } else {
              mcpConfig = {
                type: "remote",
                url,
                oauth: {},
              }
            }
          } else {
            mcpConfig = {
              type: "remote",
              url,
            }
          }

          await addMcpToConfig(name, mcpConfig, configPath)
          prompts.log.success(`MCP server "${name}" added to ${configPath}`)
        }

        prompts.outro("MCP server added successfully")
    })
  },
})

export const McpRemoveCommand = cmd({
  command: "remove [name]",
  aliases: ["rm"],
  describe: "remove an MCP server from config",
  builder: (yargs) =>
    yargs.positional("name", {
      describe: "name of the MCP server to remove",
      type: "string",
    }),
  async handler(args) {
    await bootstrap(process.cwd(), async () => {
        UI.empty()
        prompts.intro("Remove MCP server")

        const config = await Config.get()
        const mcpServers = config.mcp ?? {}

        const servers = Object.entries(mcpServers).filter((entry): entry is [string, McpConfigured] =>
          isMcpConfigured(entry[1]),
        )

        if (servers.length === 0) {
          prompts.log.warn("No MCP servers configured")
          prompts.outro("Done")
          return
        }

        let serverName = args.name
        if (!serverName) {
          const selected = await prompts.select({
            message: "Select MCP server to remove",
            options: servers.map(([name, cfg]) => {
              const hint = cfg.type === "remote" ? cfg.url : cfg.command.join(" ")
              return {
                label: name,
                value: name,
                hint,
              }
            }),
          })
          if (prompts.isCancel(selected)) throw new UI.CancelledError()
          serverName = selected
        }

        if (!mcpServers[serverName]) {
          prompts.log.error(`MCP server not found: ${serverName}`)
          prompts.outro("Done")
          return
        }

        // Check both project-level and global config files to find where the server is defined
        const [projectConfigPath, globalConfigPath] = await Promise.all([
          resolveConfigPath(Instance.worktree),
          resolveConfigPath(Global.Path.config, true),
        ])

        let configPath: string | undefined
        for (const candidate of [projectConfigPath, globalConfigPath]) {
          if (await Filesystem.exists(candidate)) {
            const text = await Filesystem.readText(candidate)
            // Check if this config file contains the server definition
            const edits = modify(text, ["mcp", serverName], undefined, {
              formattingOptions: { tabSize: 2, insertSpaces: true },
            })
            if (edits.length > 0) {
              configPath = candidate
              break
            }
          }
        }

        if (!configPath) {
          prompts.log.error(`Could not find config file containing "${serverName}"`)
          prompts.outro("Done")
          return
        }

        const text = await Filesystem.readText(configPath)
        const edits = modify(text, ["mcp", serverName], undefined, {
          formattingOptions: { tabSize: 2, insertSpaces: true },
        })
        const result = applyEdits(text, edits)
        await Filesystem.write(configPath, result)

        prompts.log.success(`Removed MCP server "${serverName}" from ${configPath}`)
        prompts.outro("Done")
    })
  },
})

export const McpDebugCommand = cmd({
  command: "debug <name>",
  describe: "debug OAuth connection for an MCP server",
  builder: (yargs) =>
    yargs.positional("name", {
      describe: "name of the MCP server",
      type: "string",
      demandOption: true,
    }),
  async handler(args) {
    await bootstrap(process.cwd(), async () => {
        UI.empty()
        prompts.intro("MCP OAuth Debug")

        const config = await Config.get()
        const mcpServers = config.mcp ?? {}
        const serverName = args.name

        const serverConfig = mcpServers[serverName]
        if (!serverConfig) {
          prompts.log.error(`MCP server not found: ${serverName}`)
          prompts.outro("Done")
          return
        }

        if (!isMcpRemote(serverConfig)) {
          prompts.log.error(`MCP server ${serverName} is not a remote server`)
          prompts.outro("Done")
          return
        }

        if (serverConfig.oauth === false) {
          prompts.log.warn(`MCP server ${serverName} has OAuth explicitly disabled`)
          prompts.outro("Done")
          return
        }

        prompts.log.info(`Server: ${serverName}`)
        prompts.log.info(`URL: ${serverConfig.url}`)

        // Check stored auth status
        const authStatus = await MCP.getAuthStatus(serverName)
        prompts.log.info(`Auth status: ${getAuthStatusIcon(authStatus)} ${getAuthStatusText(authStatus)}`)

        const entry = await McpAuth.get(serverName)
        if (entry?.tokens) {
          prompts.log.info(`  Access token: ${entry.tokens.accessToken.substring(0, 20)}...`)
          if (entry.tokens.expiresAt) {
            const expiresDate = new Date(entry.tokens.expiresAt * 1000)
            const isExpired = entry.tokens.expiresAt < Date.now() / 1000
            prompts.log.info(`  Expires: ${expiresDate.toISOString()} ${isExpired ? "(EXPIRED)" : ""}`)
          }
          if (entry.tokens.refreshToken) {
            prompts.log.info(`  Refresh token: present`)
          }
        }
        if (entry?.clientInfo) {
          prompts.log.info(`  Client ID: ${entry.clientInfo.clientId}`)
          if (entry.clientInfo.clientSecretExpiresAt) {
            const expiresDate = new Date(entry.clientInfo.clientSecretExpiresAt * 1000)
            prompts.log.info(`  Client secret expires: ${expiresDate.toISOString()}`)
          }
        }

        const spinner = prompts.spinner()
        spinner.start("Testing connection...")

        // Test basic HTTP connectivity first
        try {
          const response = await fetch(serverConfig.url, {
            method: "POST",
            headers: {
              "Content-Type": "application/json",
              Accept: "application/json, text/event-stream",
            },
            // 2026-07-28 probe: a modern server answers `server/discover` statelessly; a
            // 2025-era server rejects it, and gizzi falls back to `initialize` on connect.
            body: JSON.stringify({
              jsonrpc: "2.0",
              method: "server/discover",
              params: {
                _meta: {
                  "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                  "io.modelcontextprotocol/clientInfo": { name: "gizzi-debug", version: Installation.VERSION },
                  "io.modelcontextprotocol/clientCapabilities": {},
                },
              },
              id: 1,
            }),
          })

          spinner.stop(`HTTP response: ${response.status} ${response.statusText}`)

          // Check for WWW-Authenticate header
          const wwwAuth = response.headers.get("www-authenticate")
          if (wwwAuth) {
            prompts.log.info(`WWW-Authenticate: ${wwwAuth}`)
          }

          if (response.status === 401) {
            prompts.log.warn("Server returned 401 Unauthorized")

            // Try to discover OAuth metadata
            const oauthConfig = typeof serverConfig.oauth === "object" ? serverConfig.oauth : undefined
            const authProvider = new McpOAuthProvider(
              serverName,
              serverConfig.url,
              {
                clientId: oauthConfig?.clientId,
                clientSecret: oauthConfig?.clientSecret,
                scope: oauthConfig?.scope,
              },
              {
                onRedirect: async () => {},
              },
            )

            prompts.log.info("Testing OAuth flow (without completing authorization)...")

            // Try creating transport with auth provider to trigger discovery
            const transport = new StreamableHTTPClientTransport(new URL(serverConfig.url), {
              authProvider,
            })

            try {
              const client = new Client({
                name: "gizzi-debug",
                version: Installation.VERSION,
              })
              await client.connect(transport)
              prompts.log.success("Connection successful (already authenticated)")
              await client.close()
            } catch (error) {
              if (error instanceof UnauthorizedError) {
                prompts.log.info(`OAuth flow triggered: ${error.message}`)

                // Check if dynamic registration would be attempted
                const clientInfo = await authProvider.clientInformation()
                if (clientInfo) {
                  prompts.log.info(`Client ID available: ${clientInfo.client_id}`)
                } else {
                  prompts.log.info(
                    "No client ID - Gizzi's Client ID Metadata Document is used if the server supports it, else dynamic registration",
                  )
                }
              } else {
                prompts.log.error(`Connection error: ${error instanceof Error ? error.message : String(error)}`)
              }
            }
          } else if (response.status >= 200 && response.status < 300) {
            prompts.log.success("Server responded successfully (no auth required or already authenticated)")
            const body = await response.text()
            try {
              const json = JSON.parse(body)
              if (Array.isArray(json.result?.supportedVersions)) {
                prompts.log.info(`Protocol: 2026-07-28 era (supports ${json.result.supportedVersions.join(", ")})`)
                const info = json.result._meta?.["io.modelcontextprotocol/serverInfo"]
                if (info) prompts.log.info(`Server info: ${JSON.stringify(info)}`)
              } else if (json.error) {
                prompts.log.info("Protocol: 2025 era (no server/discover); gizzi connects with initialize")
              }
            } catch {
              // Not JSON, ignore
            }
          } else {
            prompts.log.warn(`Unexpected status: ${response.status}`)
            if (response.status === 400 || response.status === 404 || response.status === 405) {
              prompts.log.info("Likely a 2025-era server (server/discover refused); gizzi connects with initialize")
            }
            const body = await response.text().catch(() => "")
            if (body) {
              prompts.log.info(`Response body: ${body.substring(0, 500)}`)
            }
          }
        } catch (error) {
          spinner.stop("Connection failed", 1)
          prompts.log.error(`Error: ${error instanceof Error ? error.message : String(error)}`)
        }

        prompts.outro("Debug complete")
    })
  },
})

async function authNeededServers(): Promise<Set<string>> {
  const statuses = await MCP.status().catch(() => ({}) as Awaited<ReturnType<typeof MCP.status>>)
  return new Set(Object.entries(statuses).filter(([, s]) => s.status === "needs_auth").map(([name]) => name))
}

async function allternitToken(): Promise<string | undefined> {
  const env = (process.env.ALLTERNIT_API_TOKEN ?? process.env.ALLTERNIT_API_KEY ?? "").trim()
  if (env) return env
  const { Pairing } = await import("@/runtime/services/pairing/pairing")
  const stored = await Pairing.load().catch(() => undefined)
  return Pairing.tokenUsable(stored) ? stored.deviceToken : undefined
}

export const McpEventsCommand = cmd({
  command: "events",
  describe: "watch events from MCP servers and bring them into your session",
  builder: (yargs) =>
    yargs
      .command(McpEventsListCommand)
      .command(McpEventsWatchCommand)
      .command(McpEventsStopCommand)
      .command(McpEventsTemplatesCommand)
      .demandCommand(),
  async handler() {},
})

export const McpEventsListCommand = cmd({
  command: "list [server]",
  aliases: ["ls"],
  describe: "list watches, or the events one server offers",
  builder: (yargs) => yargs.positional("server", { type: "string", describe: "MCP server name" }),
  async handler(args) {
    await bootstrap(process.cwd(), async () => {
      UI.empty()
      const file = await defaultEventsFile()
      const watches = await readWatches(file)
      const authNeeded = await authNeededServers()

      if (!args.server) {
        prompts.intro("MCP Events")
        if (watches.length === 0) {
          prompts.log.warn("Nothing is watched yet")
          prompts.outro("Start one: gizzi mcp events watch <server> <event>   or see ideas: gizzi mcp events templates")
          return
        }
        for (const w of watches) {
          const l = watchLine(w, authNeeded)
          prompts.log.message(l.text, { symbol: l.icon })
        }
        const signIn = [...new Set(watches.filter((w) => authNeeded.has(w.server)).map((w) => w.server))]
        prompts.outro(
          `${watches.length} watch${watches.length === 1 ? "" : "es"}${signIn.length ? ` · run: gizzi mcp auth ${signIn[0]}` : ""}`,
        )
        return
      }

      prompts.intro(`${args.server} events`)
      const client = (await MCP.clients())[args.server]
      if (!client) {
        prompts.log.error(`${args.server} is not connected. See: gizzi mcp list`)
        prompts.outro("Done")
        return
      }
      const result = await client
        .request({ method: "events/list", params: {} } as never, z.object({ events: z.array(z.object({ name: z.string(), description: z.string().optional() }).passthrough()).optional() }).passthrough() as never)
        .catch((err: unknown) => err as Error)
      if (result instanceof Error) {
        prompts.log.warn(`${args.server} does not offer events (${result.message})`)
        prompts.outro("Done")
        return
      }
      const events = (result as { events?: { name: string }[] }).events ?? []
      if (events.length === 0) {
        prompts.log.warn(`${args.server} offers no events`)
        prompts.outro("Done")
        return
      }
      for (const e of events) {
        const mine = watches.find((w) => w.server === args.server && w.event === e.name)
        prompts.log.message(`${e.name}   ${mine ? `watching   id ${mine.id}` : "not watched"}`, { symbol: mine ? "●" : "○" })
      }
      prompts.outro(`watch one: gizzi mcp events watch ${args.server} <event>`)
    })
  },
})

export const McpEventsWatchCommand = cmd({
  command: "watch <server> <event>",
  describe: "watch one event; each one enters your session as untrusted data",
  builder: (yargs) =>
    yargs
      .positional("server", { type: "string", demandOption: true, describe: "MCP server name" })
      .positional("event", { type: "string", demandOption: true, describe: "event name" })
      .option("args", { type: "string", describe: "event arguments as JSON" })
      .option("instruction", { type: "string", describe: "what Gizzi should do when it fires" }),
  async handler(args) {
    await bootstrap(process.cwd(), async () => {
      UI.empty()
      let eventArgs: Record<string, unknown> | undefined
      if (args.args) {
        try {
          const parsed = JSON.parse(args.args)
          if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) throw new Error("not an object")
          eventArgs = parsed
        } catch {
          prompts.log.error("--args must be a JSON object, for example --args '{\"team\":\"ALT\"}'")
          process.exitCode = 1
          return
        }
      }
      const clients = await MCP.clients()
      if (!clients[args.server!]) {
        prompts.log.error(`${args.server} is not connected. See: gizzi mcp list`)
        process.exitCode = 1
        return
      }
      const listener = new EventsListener({ clients: () => ({}), deliver: () => {}, file: await defaultEventsFile() })
      const watch = await listener.add({ server: args.server!, event: args.event!, args: eventArgs, instruction: args.instruction })
      prompts.log.success(`Watching ${watch.event} (${watch.server})`)
      prompts.log.info(`id ${watch.id} · events enter this session as untrusted data`)
      prompts.outro(`stop it: gizzi mcp events stop ${watch.id}`)
    })
  },
})

export const McpEventsStopCommand = cmd({
  command: "stop <id>",
  describe: "stop a watch",
  builder: (yargs) => yargs.positional("id", { type: "string", demandOption: true, describe: "watch id from gizzi mcp events list" }),
  async handler(args) {
    UI.empty()
    const file = await defaultEventsFile()
    const watch = (await readWatches(file)).find((w) => w.id === args.id)
    const listener = new EventsListener({ clients: () => ({}), deliver: () => {}, file })
    if (!watch || !(await listener.stop(args.id!))) {
      prompts.log.error(`No watch with id ${args.id}. See: gizzi mcp events list`)
      process.exitCode = 1
      return
    }
    prompts.log.success(`Stopped ${watch.id}. ${watch.event} (${watch.server}) no longer watches.`)
  },
})

export const McpEventsTemplatesCommand = cmd({
  command: "templates",
  describe: "event templates from Allternit (official first, then community)",
  async handler() {
    UI.empty()
    prompts.intro("MCP event templates")
    const { cloudOrigin } = await import("@/runtime/providers/discovery/allternit-cloud")
    const result = await fetchTemplates({ origin: cloudOrigin(), token: await allternitToken() })
    if (result.status !== "ok") {
      prompts.log.warn(result.message)
      prompts.outro("You can still watch any event a server offers: gizzi mcp events list <server>")
      return
    }
    if (result.templates.length === 0) {
      prompts.log.warn("No templates yet")
      prompts.outro("Done")
      return
    }
    for (const line of templateLines(result.templates)) prompts.log.info(line)
    prompts.outro(`${result.templates.length} template${result.templates.length === 1 ? "" : "s"}`)
  },
})
