package com.allternit.feature.code

/**
 * The `/` commands of the coding CLI running in a Code terminal (Claude Code, Codex, Gizzi Code), keyed by the agent
 * name [AgentFrame.agent] reads off the screen. Port of web src/lib/terminal/agent-slash-commands.ts (R50).
 *
 * In Terminal mode the composer's `/` menu lists only these: picking one types it, and Send passes the text straight
 * to the terminal so the CLI runs its own command. A plain shell (no agent) gets no menu, so paths like `/usr/bin`
 * type freely.
 */
data class AgentSlashCommand(val command: String, val label: String)

object AgentSlashCommands {
    private fun c(command: String, label: String) = AgentSlashCommand("/$command", label)

    private val CLAUDE_CODE = listOf(
        c("clear", "Clear the conversation"),
        c("compact", "Compact the conversation"),
        c("context", "Show context usage"),
        c("model", "Pick the model"),
        c("resume", "Resume a conversation"),
        c("rewind", "Rewind to an earlier point"),
        c("review", "Review a pull request"),
        c("init", "Write a CLAUDE.md for this project"),
        c("memory", "Edit memory files"),
        c("agents", "Manage subagents"),
        c("mcp", "Manage MCP servers"),
        c("hooks", "Manage hooks"),
        c("permissions", "Allow and deny tools"),
        c("add-dir", "Add a working folder"),
        c("config", "Open settings"),
        c("status", "Version, model, account"),
        c("cost", "Token cost of this session"),
        c("usage", "Plan usage"),
        c("export", "Export the conversation"),
        c("doctor", "Check the install"),
        c("help", "Help"),
        c("login", "Sign in"),
        c("logout", "Sign out"),
        c("exit", "Quit"),
    )

    private val CODEX = listOf(
        c("model", "Pick the model and effort"),
        c("approvals", "What Codex may do without asking"),
        c("new", "Start a new chat"),
        c("compact", "Summarize the chat"),
        c("review", "Review the current changes"),
        c("diff", "Show the git diff"),
        c("mention", "Mention a file"),
        c("init", "Write an AGENTS.md"),
        c("status", "Session settings and usage"),
        c("mcp", "List MCP tools"),
        c("logout", "Sign out"),
        c("quit", "Quit"),
    )

    /** Gizzi Code's TUI commands (cmd/gizzi-code ink-app commands), the ones people reach for first. */
    private val GIZZI_CODE = listOf(
        c("clear", "Clear the conversation"),
        c("compact", "Compact the conversation"),
        c("context", "Show context usage"),
        c("model", "Pick the model"),
        c("effort", "Thinking effort"),
        c("fast", "Fast mode"),
        c("plan", "Plan mode"),
        c("resume", "Resume a session"),
        c("sessions", "Sessions"),
        c("fork", "Fork this session"),
        c("rename", "Rename this session"),
        c("rewind", "Rewind to an earlier point"),
        c("review", "Review recent changes"),
        c("init", "Initialize this project"),
        c("diff", "Show the diff"),
        c("commit", "Commit"),
        c("memory", "Memory"),
        c("agents", "Agents"),
        c("bots", "Bots"),
        c("mcp", "MCP servers"),
        c("skills", "Skills"),
        c("hooks", "Hooks"),
        c("permissions", "Permissions"),
        c("add-dir", "Add a working folder"),
        c("share", "Share this session"),
        c("remote", "Remote control"),
        c("config", "Settings"),
        c("theme", "Theme"),
        c("status", "Status"),
        c("cost", "Cost"),
        c("usage", "Usage"),
        c("export", "Export"),
        c("doctor", "Check the install"),
        c("help", "Help"),
        c("login", "Sign in"),
        c("logout", "Sign out"),
        c("exit", "Quit"),
    )

    private val BY_AGENT = mapOf("Claude Code" to CLAUDE_CODE, "Codex" to CODEX, "Gizzi" to GIZZI_CODE)

    /** The running CLI's commands; empty for a plain shell or a CLI with no list (then `/` just types). */
    fun forAgent(agent: String?): List<AgentSlashCommand> = agent?.let { BY_AGENT[it] }.orEmpty()

    /** The rows matching the field while it is "/" plus a prefix (no space yet); empty otherwise. */
    fun matching(agent: String?, text: String): List<AgentSlashCommand> {
        if (!text.startsWith("/") || text.contains(' ') || text.contains('\n')) return emptyList()
        return forAgent(agent).filter { it.command.startsWith(text, ignoreCase = true) }
    }
}
