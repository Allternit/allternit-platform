# Changelog

## Unreleased

## 2.28.0 (2026-12-03)

- **Claude 5.x.** Claude keeps its thinking between tool calls (signed blocks with empty text are no longer dropped), earlier turns stay unchanged between requests, and the step-limit, structured-output and temperature/top_p requests no longer fail on Claude Opus 5.5 and Fable 5.x. With your own Anthropic key, Claude's notes between tool calls show in the thinking area, and `/effort xhigh` reaches the model.

- **Allternit catalog.** The binary ships the Allternit catalog as a plugin marketplace named `allternit`. `gizzi plugin catalog` lists its plugins (✓ = added), `gizzi plugin add <id>` and `gizzi plugin remove <id>` turn one on or off, and every catalog plugin is on for a new user. A plugin you remove stays removed after updates. Plugin skills, commands and agents load in every session (terminal UI, `gizzi run`, app sessions) as `<plugin>:<name>`.
- **Removed placeholder plugins.** The 13 placeholder "builtin" plugins (9-line skills with MCP servers that did not exist) are gone; they never loaded in a shipped binary.
- **Settings file.** Gizzi's user settings now live in `~/.gizzi/settings.json` (`GIZZI_CONFIG_DIR`) for every part of gizzi, and all writes go there. Claude Code's `~/.claude/settings.json` is still read underneath it, read-only, so existing keys keep working; a key in `~/.gizzi/settings.json` wins.

## 2.27.0 (2026-12-02)

- **Live model switch.** Picking a model in a running terminal session switches that session's model (Code sheet brain switch on phone and Desktop uses the same path).
- **Attach files.** `--file` attaches files from the terminal to a project or session message.
- **Images.** `/image` results appear with the dither reveal.
- **Answer cards.** The terminal shows answer cards, and `/inbox` shows "Ready for you" cards.
- **Channel cards.** A channel-card compiler and a `render` subcommand produce the cards Slack, Discord, Teams, Telegram and WhatsApp show.
- **Universal Code Mode.** Runs have a lifecycle, discovery and status on every surface; scripts run in a sandbox with the same limits as other tools.
- **Projects.** Terminal agents take project tasks through the Factory, and a project's membership gates each turn.

## 2.26.0 (2026-11-29)

2.25.0 (2026-11-28) shipped from this same list without its own entry; 2.26.0 adds the first two lines.

- **Runtimes.** The runtime picker lists Ready runtimes first, and each choice offers only the brains it can run (`gizzi runtime list` shows the same).
- **Bot templates.** Press `t` in `/bots` to make a bot from an Allternit template, including the engineering templates. Teams are listed, and you start them in the Allternit app. A bot linked to your account shows its report-card line.

- **Updates.** One update notice, driven by a signed release feed. `gizzi update` (same as `gizzi upgrade`) updates by your install method, and `gizzi doctor` shows the method, channel and every other `gizzi` on your PATH. Install scripts read the same feed and always check the sha256.
- **Models.** The model picker shows Runtime, Brain and Bot layers with an access badge per row, locked and offline rows with the fix, and F2 for recent models. `gizzi models` shows the same. Locks come from the server's picker catalog, also used by the iOS and Android pickers.
- **Sessions.** `/sessions` lists every live session, including other CLIs' panes, with Enter to attach, `s` to steer and a "needs you" bell. `gizzi spawn <cli> "<prompt>"` starts a session, and `message_agent` works in normal sessions.
- **Remote.** `/remote` lists other CLIs' panes. A blocked session sends one "needs you" push, and you can steer it from phone, web and Desktop. `ALLTERNIT_BLOCKED_PUSH=off` turns the push off.

Full list:

- **Release feed.** The release workflow signs `latest.json` (Ed25519) and uploads it to `runtime.allternit.com/gizzi/<channel>/`, with channels `stable` and `latest`, and pushes the Homebrew formula and Scoop manifest. The updater fails closed on a bad signature, wrong channel or hash mismatch. A paused feed updates nothing. Desktop's copy says it is managed by Desktop.
- **Updater cleanup.** The old shared updater, the storage-bucket paths, the version kill switch and three footer updaters are removed. `gizzi uninstall` on a Desktop copy removes only the symlink.
- **What's new.** After a version change the header shows up to four highlight lines once. `showWhatsNew` turns it off. `/release-notes` points at Allternit.
- **Picker catalog.** `GET /api/v1/picker-catalog` on cloud-api and allternit-api. A snapshot built at build time is the fallback, then a six-hour cached live copy. `gizzi models --refresh` skips the cache and `--json` adds `rows`.
- **Local models.** Local models are what the server lists, with no placeholder rows. A local server that does not answer in one second shows as one offline row naming the config file to fix.
- **Mascot.** The approved mascot and a one-row wordmark in the header and `--help`, drawn without gaps between half blocks.
- **Slash commands.** 47 unused commands are removed. `/status` has Status, Usage, Cost and Stats tabs, with `/usage`, `/cost` and `/stats` as aliases. `/resume now`, `/resume keep-going` and `/plan view` replace separate commands; the old names still work. `/cost` and `/usage` keep their text form over Remote Control.
- **Sessions view.** `/sessions` polls every two seconds and shows status, the doing line and the last three output lines. `n` starts a session, `x` stops one after you type its exact name. `sessionsBlockedNotice` turns off the bell.
- **Spawn.** `gizzi spawn` keeps the prompt in a private task file; `--window` opens a terminal that runs only the attach command; `--dry-run` shows the plan.
- **Message tool.** The first message to a target asks you. Later ones in the session do not.
- **Live sessions.** Status keeps `blocked`, with `blockedSince`, `terminalId` and `steer` (`terminal`, `delivery` or `none`).
- **Blocked push.** One push per time a session becomes blocked, none while it stays blocked.
- **Sleep, pods and connections.** `gizzi sleep status|now|pause|resume|report`. The `/pods` and `/connections` panes (List, Grid, Deck) are hidden panes you type.

## 2.24.0 (2026-11-27)

- **Start anywhere.** `gizzi start` (and `--list` for your computers) and the StartSession tool start a session on another computer or folder, after you approve it. A session can't start one in a higher mode than its own, and only three levels deep. `POST /v1/session-start` reaches the engine through the cloud relay, even when Desktop is quit, and a paired engine opens the relay itself.
- **Knowledge.** The `knowledge_flag` tool and `/knowledge` flag wrong or stale facts and turn skills on. Approved knowledge and a "From past chats" block ride each turn (never in incognito), skill-growth ideas sync as proposals, and `memory_recall` takes date, session and neighbor filters.
- **Code Mode.** The `mcp_script` tool runs a short script over your connected apps' tools in a QuickJS sandbox, in the terminal too, and runs your PreToolUse/PostToolUse hooks. `gizzi mcp add <name> <url>`; typed MCP results show as rows.
- **Agent browser.** Needs-you prompts (fill a credential, hand off to you, masked secrets) show in the TUI and ACP; re-runs go through the target computer's own runtime.
- **Signatures.** `request_signature` asks a person to sign and shows a card; the agent can never sign.
- **TUI.** Tool rows get a glyph per kind and a check when done; job toasts; usage windows and pace; readable session titles; per-session Remote Control state; Allternit Open in the model list.
- **Approvals.** Approval push is on by default; skill approvals reach you at session start. Tools your account blocks are refused.

## 2.23.0 (2026-11-25)

- **`gizzi do`.** Run one tool from a connected app from the terminal, the Island bar's terminal door. It talks to the runtime (local first, then the cloud relay), fills the tool's blanks and shows the review and receipt. The Island bar is off until the `bar.island` flag is on.
- **`gizzi team`.** `map`, `asks`, `rules` and `grant` show and change who can use which app; `asks --approve|--decline` decides a routed ask.
- **Direct MCP tool calls.** The engine can call one MCP tool in an explicit session, resolved through your MCP proxy.
- **Plans are artifacts.** Leaving plan mode saves the plan as an artifact (`art_plan_<session>`). It is marked approved after Yes and done when every todo completes, and the TUI plan prompt has Open in Allternit. `gizzi artifact list` leaves plans out; `--plans` adds them.
- **Agent modes registry.** The 16 agent modes come from one registry shared with the apps.
- **Image mode.** The picture engine is picked for you (GIFs too); the engine buttons are gone.
- **Empty states.** Empty lists show one plain line with the next step.
- **Sign-in text.** Signed-out and API-key errors say the same plain sign-in message. Memory Drive quarantines entries from another source instead of failing.

## 2.22.0 (2026-11-25)

- **Apps and live links.** `gizzi app` lists, installs and opens your apps; `gizzi share <port>` starts a live link from this computer, and `/share links` shows your links. Live links need the relay; until it is set up on a deployment, starting one says so.
- **MCP tasks and questions.** Long-running MCP tool calls run as tasks with progress, and a server can ask you a question mid-call; both stream into the session.
- **Skills from MCP servers.** `skill://` resources from connected MCP servers become skill commands.
- **Phone runs.** A step ticker follows a phone task as it runs.
- **Pull requests.** `/pr` shows the merge state.
- **Progress dots.** Media and audio generation show a braille dot progress line.

## 2.21.0 (2026-11-24)

- **Block titles on more views.** Bots, Computers, MCP, Settings and the plugin marketplace title each block by its type.
- **Runtime and model in the footer.** The prompt footer shows `runtime | model`, the same pair the composer chip shows in the apps.

## 2.20.0 (2026-11-24)

- **Adopt a terminal session.** `gizzi agents adopt` moves a coding CLI session running in Terminal, iTerm2 or Ghostty into an Allternit terminal, keeping the flags it started with.
- **Live sessions for every coding CLI.** Each session reports who holds it, the flags it carries and whether it can move.
- **Pictures and clips.** Images and motion are routed by the prompt; ChatGPT pictures run in this device's ACI browser and report progress (`pane_render.progress`) while they render.
- **Clearer chat errors.** The chat stream carries the error code and when a limit resets.
- **Plan rules per runtime.** Runtimes follow the plan's rules, the server checks them, and installs warn first.
- **Computers console.** Restore from a backup works from the CLI again.
- **Block titles.** TUI views title each block by its type.
- **Fixes.** The ChatGPT connection row is device sign-in only, model refresh is safe when idle, and teleport falls back past a stale `ALLTERNIT_API_TOKEN`.

## 2.19.0 (2026-11-21)

- **Runtimes, brains and bots.** Gizzi reads the shared runtime registry (`GET /api/v1/runtimes`, v3): every coding CLI is a runtime with its own look, brains and options, the same list Desktop, web and the phone apps show. `gizzi runtime` lists them.
- **Antigravity over ACP.** `agy` runs over ACP (`agy acp`) with attachments, model and thinking level; an append-only system layer and the tool broker keep Allternit's rules on top of each runtime's own.
- **Live runtime web apps.** A runtime that has its own web app can open it on the local gateway (`/api/v1/runtimes/:id/live`, owner only).
- **Computers console.** `gizzi computers console` lists your computers with meters and Needs attention; `/computers` opens the view in the TUI; forward a port, manage SSH keys and run a saved snippet on a computer.
- **Autopilot and away.** `/autopilot` and `/away` for the Workspace: let your bots act on suggestions within your limits while you're away, with a digest when you're back.
- **More connections.** `gizzi connect more` browses the live connections catalog.
- **Fixes.** New terminal panes no longer inherit a parent Claude Code session.

## 2.18.0 (2026-11-20)

- **Allternit Sleep.** Gizzi sends Sleep signals (idle, resume, before compaction, session end) when Sleep is on, and local autoDream stays off so only one consolidator runs. `gizzi memory sleep status|run|report|undo|on|off`, `gizzi memory disputes [resolve]` and `gizzi memory pages`; Sleep rows in the TUI `/memory` view.
- **Memory conflicts.** Recall shows conflicting memories to the model with both sides and a pick; a conflict that needs you is asked once per session, and the answer resolves it.
- **Reminders from Sleep.** Fired Sleep reminders arrive at the start of a turn, in the CLI and in the Desktop runtime.
- **Claude organization.** The `claude-org` provider bills chats to your own Claude organization (`<model> (your organization)`). `gizzi auth link claude-org` / `unlink claude-org`, and a "Claude organization" line in `gizzi auth status`.
- **Apps with access.** `gizzi auth apps list`, `apps cap <app> <dollars>` and `apps revoke <app>` for apps that use Sign in with Allternit.
- **Fixes.** `time` lookups read a named place in its own zone and no longer match "in/at/am" inside words; the computer-use prompt is back under its size cap; `bun test` no longer depends on the machine it runs on.

## 2.17.0 (2026-11-19)

- **Worktrees.** `worktree_enter` and `worktree_exit` move a session into its own git worktree, only when asked. Exit keeps a tree that has uncommitted or unpushed work, and never removes a tree another session made.
- **Second opinion and PR comments.** `second_opinion` runs a read-only reviewer and returns a verdict with reasons. `pr_comments` lists and replies to PR comments through `gh`; a reply asks first.
- **Status while it works.** Long-running tools carry a short label, `status_update` shows the current phase, and a quiet check-in arrives after 10 silent minutes. `feedback_note` keeps notes on this device (`/feedback notes` in the TUI).
- **File search with citations.** `resource` searches and reads chat files, uploads and Files drive items, and answers cite lines (`name:L10-20` in the TUI). Answers that used memory show "used memory (n)".
- **Phone and voice.** Phone calendar, reminders and location tools; `user_location` uses the location shared with a message. `voice_control` works on voice turns, and `end_conversation` can end Gizzi's own chats after a warning.
- **Phone maps.** `gizzi` phone maps, explore, forget-map and stop; `task --vision`; map steps show in the outcome.
- **Prompts.** Safety, care, chat and code prompts fixed and extended (vendor gap review G1–G2); web, search, connector and MCP results are fenced as untrusted text.

## 2.16.0 (2026-11-17)

- **Gizzi is the assistant.** Chats and the TUI introduce the assistant as Gizzi. The built-in agents and the TUI, voice and coordinator prompts are rewritten (prompts wave 3); the answer manual loads only the template a turn picks.
- **Time and messages.** `current_time` gives the user's time and zone. `send_user_message` hands a finished file or an update to the user, with an optional push to their phone.
- **Scheduled tasks.** `automation` makes, lists, changes and runs reminders, recurring runs and quiet checks (heartbeats). A scheduled run refuses approval asks, because nobody is there to answer them.
- **Questions that do not block.** `ask_user_later` leaves a question in the dock and in Decisions and keeps working.
- **Agent control.** `wait_agents` and `agent_control` (interrupt, resume, message, close) work on the session's own agents; closing one asks. `tool_search` replaces `select_tools`. `get_context_remaining` and `history_recall` show the context left and the history that compaction removed.
- **Access.** Computer actions have access tiers and an action reviewer. `folder_access` asks before gizzi's own tools touch a folder outside the project.
- **Browser.** `pane_browser` acts on element refs from `read_page` and `find` and refuses a stale ref or a changed host. `browser_tasks` runs hidden browser tasks (app clients). `capture_screen_context` lets the app show what is on screen, once per session after a yes.
- **Recall.** `thread_recent` and `thread_read` read the user's earlier chats as records, `resource` reads large tool output saved in the session, and `memory_list` lists Memory Drive topics; memory edits show conflicts for review.
- **Connectors and settings.** `connector_search` finds and loads connected apps, `connector_suggest` offers one to connect, and `settings` reads or changes Allternit settings (a planning session cannot write).
- **Cards.** `lookup` returns one fact as a card (weather, time in other places, conversion, link preview, places, credited images). Writing blocks show drafts to send or keep.
- **Batches and waits.** `agent_batch` runs one worker per CSV row, sample first, and always asks. `sleep` is a short wait that ends early when the user writes.
- **Code sessions** report needs input and ready for review.
- **Store-billed plans.** Plans bought through Apple or Google show as store-billed.
- Fix: on Windows the pane engine daemon no longer holds the caller's stdout open.
- Fix: a host with a port (`localhost:3000`) is read as a host, not a URL scheme, in `pane_browser`.

## 2.15.0 (2026-11-16)

2.14.0 on npm and Homebrew carried the right code (main f2f120791) but reported `2.13.0` from `gizzi --version`, because its version was not bumped first. 2.15.0 replaces it.

- **Files drive in the terminal.** `gizzi files` commands, `/files` in the TUI, `/context files`, and `allternit-files-mount` on Linux. Shown only when your account has the Files drive turned on.
- **Project pad in `/projects`.** The project list shows each project's pad text.
- **Android phones without adb.** Android phones running the Allternit app show up as app phones, with the screen-sharing state; taps work after you allow them on the phone.
- **Freeweights.** `gizzi models publish` uploads a model; usage comes from your account and community status shows in the list.
- **Allternit Cloud models need credits.** Free accounts no longer include about $2 a month of Cloud usage. On an account with no Cloud credits, `gizzi models` and `/model` keep Cloud rows listed and tag them `needs credits` (a row served through an API key you connected stays unlocked); choosing one in `/model` keeps your current model and prints the packs ($10, $25, $50, $100) and https://ai.allternit.com/settings/billing. Cloud's 402 `credits_required` / `credits_exhausted` is matched by its code, not its text, in the TUI and on the session error (`metadata.code`), so Desktop and web can show the same disclosure. `/keep-going` with no credits shows the packs and opens Settings › Billing.

- Fix: a `gizzi serve` whose paired credential was revoked on the server no longer calls the platform forever. Instance registration stops its refresh loop on the first 401 and logs one warning to run `gizzi pair`; the subagent catalog sync skips tokens the server rejected (401/403) for the rest of the process. Network errors and 5xx keep retrying.

## 2.13.0 (2026-11-14)

- **Custom tools on CLI workers.** `gizzi worker --tools-file <path>` (or `ALLTERNIT_WORKER_TOOLS_FILE`) runs a self-hosted agent's custom tools as commands: `{"tools":{"<name>":{"command":[...],"timeout_ms":30000}}}`. Before, the CLI worker answered custom tools with an error.
- **Custom tools reach subagents and `batch`.** A subagent's tool calls go to the root session, so its custom tools run on the same workers.
- **Clashing tool names are refused before the message is stored.** A custom tool named like a built-in or MCP tool gets `409 custom_tool_conflict` with the tool and what it clashes with.
- **`gizzi runtime status`** shows how many server replicas are live. Workers release a session's worker when it goes idle; `--help` explains `reclaim_older_than_ms`.
- **`gizzi models pull` / `verify`** print the Freeweights verification line.

## 2.12.0 (2026-11-14)

- **Plans with no computer.** `gizzi connect` shows plan rows that run on Allternit ("no computer needed"), shows the risk notice in the terminal and asks `[y/N]` before connecting. Connected plans appear as `plan/<vendor>/<model>` and `copilot-plan/<model>`.
- **ChatGPT direct sign-in.** `gizzi connect chatgpt` signs in to your ChatGPT plan on this machine (OpenAI's open sign-in, PKCE, loopback); models appear as `chatgpt/<model>`. `gizzi connect status|disconnect <id>`, `--json` for Desktop.
- **Plans answer only you.** Plan models chat only, with tools off, and only for messages you type in the TUI. `gizzi run`/`-p`, bots, missions, cron jobs and side calls refuse them.
- Fix: macOS Keychain reads returned empty for printable secrets.

## 2.11.1 (2026-11-14)

- **Smaller model requests when a session has tool rules.** Tools that a session's permission rules deny (for example a hosted agent's "deny everything, then its own tools") are no longer sent to the model at all. Before, their schemas went out on every request and a short hosted-agent turn cost about 134k input tokens.

## 2.11.0 (2026-11-13)

- **`gizzi connect`:** list every connection with the same four status words and connect from the terminal — keys, device codes, paste-back.

## 2.10.0 (2026-11-13)

- **Fixed: the bash tool works again in the installed binary.** Since the compiled builds embedded the shell parser, every bash call in gizzi 2.9.0 (including the copy inside Allternit Desktop) failed with "asset.startsWith is not a function". Running from source was not affected.
- **`gizzi worker`:** runs sandboxed tools for a self-hosted Allternit Agents Server. It polls the server over outbound HTTPS, claims work for one environment, and runs bash and file tools in `/workspace` (sandbox-exec on macOS, bubblewrap on Linux) with the environment's network rule (`none`, `limited` or `full`). Flags: `--server`, `--environment`, `--environment-key`, `--block-ms`, `--drain`, `--reclaim-older-than-ms`, `--auto-stop`, `--on-work`.
- **`gizzi runtime register --self-hosted`** and **`gizzi runtime status`** connect the CLI to your own Agents Server and show its workers and queue depth.
- **Self-hosted model providers:** Amazon Bedrock, Google Vertex AI, Microsoft Foundry and an HTTP gateway (Anthropic Messages, Bedrock, Vertex or OpenAI-chat format), picked by the server's settings.
- With `ALLTERNIT_SELF_HOSTED=1`, gizzi makes no calls to allternit.com.

## 2.9.0 (2026-11-12)

- **Run code on attached files:** the new `run_code` tool runs Python on attached CSV, XLSX and JSON files in a strict OS sandbox (no network, no access to your home folder) and returns tables, charts and files. Claude Code and Codex brains reach it through the bridge.
- **Edit a sent message:** `/edit` (alias `/edit-last`) rewinds to your last message and puts its text back in the composer. On Desktop and the web, replaced replies are kept as versions you can flip between after a reload.
- **Share a thread:** `/share` publishes a read-only link to the current thread; `/share off` turns it off.
- **Memory:** `gizzi memory list`, `gizzi memory edit <id> "<text>"` and `gizzi memory forget <id>`.
- `gizzi usage` shows your Allternit Cloud inference usage (`--days`, `--group-by`, `--project`).
- **Fixed:** an attached upload no longer crashes the turn; CSV, JSON and spreadsheet attachments reach the model as text instead of being rejected by the provider.

## 2.8.0 (2026-11-12)

- **Service status:** `gizzi status --services` shows status.allternit.com's components; `gizzi doctor` checks it; `/status` has a Services line.
- **Fixed:** `gizzi teleport <session>` accepts a Claude or Codex session id again (2.7.0 rejected it with "must start with ses"). The same fix covers the apps' Teleport action.
- `gizzi phone` task follow prints the step label and the waiting label.

## 2.7.0 (2026-11-11)

- Pet offers: after a failed command or turn the terminal pet offers a fix; type `/fix` to run it. `/pet offers on|off` turns offers off. Failures also reach the Desktop pet.
- A turn can turn on the computer tools for itself with `metadata.tools.computer: true`.
- Phone tasks and runs with approvals.

## 2.6.0 (2026-11-10)

### Added
- **`gizzi debug model`:** the config files, the merged values, the default model with its reason, and whether the runtime and the TUI agree.
- **`gizzi models --json`**, and `default`, `current` and `not signed in` tags on the rows. The last line shows the default model and why.
- **Live model lists** for the Codex, Antigravity and Grok CLIs, cached for 6 hours (`gizzi models --refresh` re-reads them).

### Changed
- **One model list:** `gizzi models` and the `/model` picker show the same rows in the same order: sections, signed-in CLIs in a fixed order, models in the vendor's order. The picker has section and provider headers and a detail line.
- **One default model:** your pick, else Allternit Cloud on a paid plan, else the first signed-in CLI brain. `gizzi run`, `gizzi exec`, the TUI, swarm, mission and ACP all use it.
- **`--effort`** accepts every level the picked model has.
- Swarm and mission workers use your default CLI brain unless you pass `--brain`.

### Fixed
- The TUI no longer starts on `antigravity/default`, and a run with no `--model` no longer uses a stale local model from an old config file.
- The model and thinking level you pick now reach the Antigravity, Grok and Kimi CLIs. Before, those CLIs ran their own default.
- Retired model ids are gone from the list (old Claude ids, `gemini-3.7-flash-high`); a saved choice of one moves to its replacement.
- Models a CLI marks as hidden, a duplicate Ollama entry, and placeholder models for local servers that report no models are no longer listed.
- Antigravity (Keychain sign-in) and Qwen (API-key setup) no longer show as signed out.
- A failed `gizzi run` or `gizzi exec` turn exits with code 1.

## 2.5.0 (2026-11-10)

### Added
- **Missions:** `gizzi mission start "<goal>"` or `/mission <goal>`. An orchestrator plans 1 to 5 milestones, you approve or edit the plan, and a detached runner works each milestone with parallel workers, runs its check command and retries failures up to a limit. `gizzi mission land` merges a finished mission. `--on <runtime>` runs the orchestrator's turns on a paired computer.
- **Pause all bots:** `gizzi agents bot pause`, `resume` and `pause --status` (short form `gizzi bot pause`). While paused, routines, loops and automatic replies are on hold on every surface; your own messages still run. A `bots paused` chip shows in the footer and in `/status`.
- **Mac Messages tools in a session:** a held iMessage send shows as waiting for your approval, a message draft shows who it is for and its text, and a Messages search shows its matches.

### Changed
- Gizzi's own loops and scheduled agent routines obey the pause switch.

## 2.4.0 (2026-11-09)

### Added
- **`/usage`:** your Allternit plan (Free, Plus, Max or Ultra), credits, Cloud balance and the monthly meter, then each signed-in CLI brain's plan limits. A `credits` chip in the footer.
- **Thinking levels per model in `/model`:** a second column shows each model's level, and ←/→ cycles only the levels that model takes.
- **`/customize`:** the A://TERNIT OFFICIAL shelves and the directory for skills, MCP servers and commands. Enter opens an item's page; `a` adds it the way Desktop does.
- **MCP Apps:** a tool result that comes with an app gets a **View in browser** line.
- **`/decisions`:** every question and approval agents are waiting on, across all sessions, answered from one list, with a `⚑` footer badge.
- **`gizzi computers ls/start/stop`** and **`gizzi run --on <runtime>`** to run a turn on a paired computer.
- **`/pr`** with live checks and `✓ ✗ ●` counts on the PR badge, **`/projects`**, **`/routines`** (next runs, pause and resume) and **`gizzi artifact share`**.
- **Edit a plan before it runs:** press `e` on a plan approval to open it in `$EDITOR`.
- **Errors after an edit, on by default:** each Edit or Write tool line shows new errors from the file's language server (TypeScript, Python, Go when installed). `GIZZI_DISABLE_LSP_DIAGNOSTICS=1` turns it off.
- **Long-running MCP tools** run as tasks with status in the tool line; Esc cancels them.
- **Web search through Allternit's own route** when you're signed in, with the public endpoint only as a fallback.
- **Review presets:** `/review security|perf|tests|diff`, with one findings format and a verdict line.

### Changed
- The `/teleport` placeholder is gone; use `gizzi teleport` and `gizzi run --on`.

### Fixed
- Prompt slash commands reach a CLI brain with their full prompt, not just their name.
- The Max plan no longer shows as "Super".

## 2.3.1 (2026-11-09)

### Fixed
- **Remote Control:** slash commands that only run in the terminal (like `/remote`) no longer show up on the phone or web as raw markup, and the session title comes from your first real prompt.
- **Remote Control:** after the engine restarts (for example a Desktop update), the terminal re-sends the whole session at once, so a turn that ran meanwhile isn't missing on other surfaces.
- The context meter no longer drops to 0% after you stop a turn with Esc.

## 2.3.0 (2026-11-09)

### Added
- **PDFs from templates:** `gizzi pdf render <invoice|report|ticket|minutes|receipt> --data x.json -o out.pdf` and `gizzi pdf templates`. Three themes, Letter or A4, `--html` for the page instead.
- **Measured loops:** a loop can carry a Loop Card (instrument command, better is lower or higher, keep bar, noise runs, pairs). Each attempt is measured against an A/A noise floor, kept and committed or reverted, and written to a ledger, rejects included. `/loop` prints the card.
- **Teleport:** `gizzi teleport <session> --to cloud|local` moves a live Claude or Codex session, with your uncommitted changes, between this Mac and your cloud computer, and resumes it there.
- **Message delivery:** messages to agents show Queued, Pushed, Delivered and Read. A closed Claude session is woken with `claude --bg --resume` to take a message; Codex turns are steered or started.
- One machine id per computer (`~/.allternit/machine-id`), shared with Desktop, so gizzi and Desktop on one Mac count as one machine.
- **Remote Control:** a terminal session shows up live in Desktop, ai.allternit.com, the phone app and iOS with a Terminal badge. From there you can read it, steer it, answer its approvals and questions, and stop it. `/remote` shows a QR code and links; `/desktop` opens the session in Desktop.
- **CLI brains in the TUI:** `claude-cli/…` and `codex-cli/…` models run in the terminal app. The model list follows Desktop's rule: Allternit Cloud plus your own signed-in CLIs and keys. `--model` works at launch.
- **Steer or queue while the agent works:** Enter steers, Tab queues, Ctrl+X Enter stops and sends. Next-step suggestions are on, and a recap shows when you come back.
- **Output:** one tool line per call with live command output, highlighted code, 256-color diffs, and a done or stopped line with time, files and tools. A failed turn shows its real cause and a command to run.
- **Swarms and the Factory board:** `gizzi swarm`, `gizzi board`, `/swarm`, `/board` and a footer badge.
- **New startup header:** an animated pixel Gizzi (the real image in iTerm2, WezTerm, Kitty and Ghostty) and the braille wordmark with the version on the same line. Set `headerArt` to `auto`, `image`, `blocks` or `none`.
- `artifact_check`: the model looks at a page or design at phone, tablet and laptop widths (the app renders it) and gets pictures, sideways scroll, script errors and blank screens; with a reference picture, a likeness and the regions that differ. It says stop after 3 checks without progress.

### Changed
- Unfinished commands are hidden unless `GIZZI_EXPERIMENTAL_COMMANDS=1`. Docs links point to docs.allternit.com.

### Fixed
- A loop or routine step killed by a signal now counts as failed, not passed.
- `pane_render` sync events now carry a native video's duration, fps, motion blur, audio and timeout; without them the app dropped the request.
- Saving settings no longer stops running agents or drops waiting questions.

## 2.2.15 (2026-10-27)

### Added
- `gizzi agents tree`: one leased worktree per agent, seeded from a warm copy of main, with
  checkpoints and rewind, overlap warnings, `done` to land and clean up, and a reaper that
  removes only merged, idle, clean trees. See the Agent Trees docs.
- Sessions created with `isolation: "worktree"` now run in their own tree.

### Changed
- Planning, debugging, docs writing and summarizing are bundled skills; the subagent catalog
  is down to 11 types. A task naming a folded type gets a pointer to the skill.

### Fixed
- `/status` reports auth "none" instead of failing when no key is set.

## 2.2.14 (2026-10-26)

### Added
- Subagent catalog: 15 built-in types (explorer, planner, builder, code-reviewer, verifier,
  debugger, web-researcher, browser-operator, computer-operator, docs-writer, data-analyst,
  ui-designer, release-engineer, security-reviewer, scribe). Each has a model class
  (`small`, `standard`, `deep` or `inherit`), tools and a step cap. A subagent with no model
  now runs on the small class instead of the parent's model, so delegated work costs less.
  `general`, `explore` and `plan` still work as aliases.
- Task events carry the subagent's face, title and accent, so the app draws a face for it.
- Your own subagent types from Settings → Subagents sync to `~/.gizzi/agents` at start, and
  the catalog is exported to the Claude Code and Codex brains
  (`GIZZI_SUBAGENT_SYNC_OFF`, `GIZZI_NO_BRAIN_AGENTS` turn these off).
- Pager quiet hours, one-task grants, and threads as war rooms.

### Changed
- A turn no longer waits seconds for Memory Drive; instructions build while tools load.
- Codex reasoning summaries stream live. Codex searches, commands, patches and MCP calls show
  as steps, and web searches carry their query.
- ACP tool calls are named by kind. OpenCode and DevEco JSON events are read.

### Fixed
- Picked-up CLI sessions show tool calls as steps.
- An ACP tool reported finished in its first update now closes.

## 2.2.13 (2026-10-23)

### Added
- Decision trees in the terminal: `AskUserQuestion` takes `risk`, `context`, and per-option
  `recommended`, `caution` and `then`. A picked option with a follow-up opens it as a "Then"
  step, and the answer comes back as "Option → Follow-up choice".

### Fixed
- Every tool call on a remote OpenAI-compatible model (Allternit Cloud Kimi K3, DeepSeek V4)
  failed on the next turn with "incomplete parallel tool calls". Tool results were sent as user
  text while the call stayed open. Remote servers now get native system and tool messages, with
  each call's results right after it. Servers on this machine (mlx, llama.cpp, Ollama) keep strict
  user/assistant turns.
- The first request after an idle gap could fail with "The socket connection was closed
  unexpectedly". It now retries once on a fresh connection.

## 2.2.12 (2026-10-23)

### Added
- Decision trees in the `question` tool: optional `risk`, `context`, and per-option
  `recommended`, `caution` and `then` (a follow-up question). The answer comes back
  as the chosen path, e.g. "Ship a hotfix → After the tests". The app draws it as a
  branching graph in the question card and the Tasks "Decisions" deck.
- `glance` tool: the agent writes a one-line status (80 characters) that the app
  shows on the session's sidebar row. Empty text clears it. Also in the CLI bridge.
- Project panels from `.allternit/panels` files.

### Fixed
- Questions asked through the phone and remote paths showed up nowhere, and their
  answers never reached the agent: a second copy of the question store kept its
  own pending list. There is one store now.

## 2.2.11 (2026-10-23)

### Added
- Repo map in every Code prompt: a ranked map of the project's files, exports and
  importers (from the codemap scanners), boosted for files the session touched and
  updated as files change. `gizzi codemap map` prints it; `repoMap: false` or
  `GIZZI_NO_REPO_MAP=1` turns it off. A "Repo map" row in the context breakdown.
- `lsp` tool `rename`: renames a symbol across files through the language server,
  as one edit with one permission prompt and normal undo.
- `symbol_edit` tool: replaces a whole function, class, method, interface, type or
  variable by name.
- Review verdicts: `/review` on local changes runs a fresh reviewer that answers
  PASS, FAIL (with file and line) or PARTIAL. `/review pass` fixes and re-reviews
  until it passes. `gizzi run --review` exits 0 / 3 / 4; `--review-until-pass`.
- Goal rounds run the project's checks (typecheck, tests or `goal.checks`) and a
  review between rounds, and move to `models.jobs.goalEscalate` when stuck.
- `models.jobs`: a model per job (explorer, coder, review, goalEscalate,
  summarizer).
- Server routes for the app: `/config/model-jobs`, `/session/:id/review(s)`,
  `/review`, `/codemap/graph`, `/file-editors`; events `review.*`,
  `codemap.activity`, `file.contended`.

### Fixed
- Claude Code runs on cloud computers (root container).

## 2.2.10 (2026-10-22)

### Added
- `suggest_task`: in an app bot's own chat, the bot can suggest a task to its
  user. The task waits as a `proposed` thread until the user says Go ahead (the
  work runs in that thread and the result comes back to the chat) or Not now.
- `pane_artifact` has an `open` action, so agents open attached files themselves.
- Thread statuses `proposed` and `declined` in the threads client and `gizzi thread`.

### Changed
- Typecheck and lint run on TypeScript 7 (native compiler).

## 2.2.9 (2026-10-21)

### Added
- Agents on one canvas: `artifact_suggest` (with controls), `artifact_claim` /
  `artifact_release` for design canvases, artboard suggestions, agent presence
  heartbeats, and agent comments. `artifact_comment` can pin a question to a frame.
- Ops sheets: the `ops` artifact kind (status, logs, actions).
- Agent run tree: session tasks carry model, cost, tokens, failures and nested
  child tasks.
- Bot avatar on the agent cursor: `computer.action` events carry the actor and step.
- Agent network: live-session delivery (push, turn or pull into a running CLI
  session), live sessions with an inferred "doing" status, and the team roster.
- Code mode: linked PRs per code session (`session.prs.*` in the SDK), and a
  cloud code environment applied when a session starts. Secrets are redacted and
  egress hosts are matched against the environment.
- CLI brains get `todowrite` (Cowork Progress works with Claude CLI) and a
  question tool on the CLI bridge.
- Context panel: every row filled for every brain. BrainRelay measures what coding
  CLIs actually send, and signed-in app brains report their context from the page.
- Phone app accounts and usage windows; one coding-CLI catalog with custom CLIs.

### Fixed
- Codex asks through the bridge's question tool, not its own `request_user_input`.
- No stray questions from internal completions or deleted sessions. After answers
  arrive, the agent carries on with its task.
- CLI agent errors show their message instead of `[object Object]`. The app's poll
  requests no longer fill the log.
- A plain-text 404 from an older cloud now means "no suggestions route", not "missing artifact".
- `artifact_create` tells the agent to mention the artifact by its title.

## 2.2.8 (2026-10-18)

### Fixed
- Plan mode with an installed coding CLI as the model. The CLI used to run
  with every permission bypassed, was never told where the plan goes, and had
  no `plan_exit`, so a plan could not be handed over. A CLI with its own plan
  mode now runs in it, and Gizzi answers that mode's permission questions:
  the plan file may be edited, presenting the plan asks the Build Agent
  question, and everything else is refused. A CLI with a sandbox plans
  read-only. Every CLI gets `plan_exit`. The CLI ends its turn once the
  question is asked, and a yes starts the build turn, however long the review
  takes.
- `gizzi run` serves the session on a loopback port (`--port`), so an
  installed CLI reaches the session's tools instead of another server on
  port 4096. `gizzi run` exits once the run finishes; it used to hang after
  the answer. `gizzi run --attach` no longer fails with "No context found for
  instance".
- Factory: messages sent to a Claude Code pane no longer queue forever; folded
  pastes count as delivered; `node list` shows every open node; spawning
  pre-trusts the work folder.
- Memory Drive: a forgotten agent memory no longer comes back at the next sync.

### Added
- Windows: terminals and the Factory engine run in Desktop (named-pipe pane
  transport, cmd.exe runner, Windows file locks); the Model Lab local engine
  ships on Windows with GPU detection and readable start errors.
- Memory Drive activity log: memory_recall and memory_write report to it.
- MCP tool pinning: app bots only call the tools pinned for them, and new
  tools are approved from the inbox.

### Removed
- The unshipped "Sign in with ChatGPT" provider (it was behind a flag that was off).

## 2.2.7 (2026-10-16)

### Added
- Built-in craft skills for visual work, available to every model: `motion-reel`
  (motion-graphics videos with a synced score), `brush-film` (hand-painted
  animated shorts in p5.brush), `film-studio` (review contract for video work),
  `ui-motion` (product UI motion with a frame-strip check), `visual-design`
  (UI design with a desktop and phone screenshot review) and `generative-art`
  (seeded generative art with a parameter viewer). They are brand-neutral and
  carry their own scripts and templates, which are extracted to
  `skills-builtin/` in the data directory on first load. A user or project
  skill with the same name still overrides them.
- When signed in, each message you type in the TUI is sent to Memory Drive's
  capture intake (Settings → Memory → Sources → Gizzi), so Memory Drive can
  learn from CLI sessions. Turning that source off, being signed out or
  offline, or an older API all skip it quietly.
- `message_agent` sends a trace id and an idempotency key with every hand-off,
  and returns a receipt. A terminal bot's inbox holds further messages from
  the same sender after a short burst and says why, to stop bot-to-bot loops.

### Fixed
- Skills in a project's `.allternit/skills` folder (where the Skill Builder
  and skill import write) now load in sessions.

### Removed
- The `bonsai-local` local-model driver and its model registry entry. No
  local model ships with gizzi-code.

## 2.2.6 (2026-10-14)

### Fixed
- Wait for the CLI stop acknowledgement even when its task-stopped notification
  arrives first. Give the CLI time to persist final task state before shutdown.

## 2.2.5 (2026-10-14, release cancelled before publication)

### Fixed
- Claude CLI background jobs now appear in Tasks with live output and provider
  status. The CLI remains connected after its foreground reply while work runs.
- Stopping a CLI task targets that task and waits for provider acknowledgement.
  Lost CLI connections show interrupted work, and bot tool permissions continue
  to apply to background work.

## 2.2.4 (2026-10-14)

### Added
- Background tasks: `bash` with `run_in_background` runs the command as a
  durable background task. Its output streams as `background.task.updated`,
  the exit code settles it, and `task_stop` kills the process tree. Not
  available while the session runs in a VM. Background subagents use the
  same task record, so Desktop and the web can show a background-tasks pane.
- `createAllternitEmbedder`: brain memories can embed through the shared
  local EmbeddingGemma 2 server (`ALLTERNIT_EMBED_URL`, default
  `http://127.0.0.1:7719`), the same vector space allternit-api uses.
- Artifacts v2 model tools for every model: `artifact_create`,
  `artifact_update` and `artifact_read`. They save to the cloud store
  (`/api/v2/artifacts`) when gizzi has a credential; otherwise the result
  carries the whole artifact with `persisted: false` and the app saves it
  under the same id. CLI agents get them over the session MCP bridge too.
  `GIZZI_DISABLE_ARTIFACT_TOOLS=1` hides them; `GIZZI_ARTIFACTS_OFFLINE=1`
  skips the cloud.

### Changed
- Bots with no allowlist now ask before running shell commands, writing
  files or fetching from the web.

## 2.2.3 (2026-10-07)

### Added
- `gizzi agents model <bot@team> <model>`: change a Terminal bot's model.
  It applies on the bot's next start; `--restart` relaunches it now and the
  conversation resumes; `--clear` goes back to team.yaml's model. Saved in
  `overrides.json` next to `team.yaml`, so your team file isn't rewritten.
- `gizzi agents handoff <bot@team>`: hand a Terminal bot's seat to a fresh
  session, with a handoff note of where it left off.
- `gizzi workspace node handoff <dag>/<node> --to <agent>`: pass a claimed
  node to another agent, with a note in its PROGRESS.md.
- `gizzi orchestration threads list|show|new|steer|resolve` and
  `gizzi orchestration coordinate <project> "…"` (the project's
  Coordinator).
- `gizzi workflows template save <file>`.
- Starting a run from a project creates the project's campaign.

### Changed
- The Factory's terminal engine no longer has SSH remote attach (it could not
  work in the Factory). Other computers will join through Allternit
  Computers.
- Messages, help and `--version` in the terminal engine use the Factory name
  instead of `ao`.

### Fixed
- The config warning in the terminal view keeps its fix-it command visible on
  narrow terminals.
- A node handed to another agent keeps its new owner after a ledger rebuild.

## 2.2.2 (2026-10-06)

### Fixed
- `gizzi agents harness list` showed the Allternit MCP server as broken for
  every harness, and `harness sync` would have written a `~` path that
  `node` can't open. The server's path is now expanded.
- The Factory's terminal window title and first-run screen use the Factory
  name instead of `ao`.

## 2.2.1 (2026-10-06)

### Fixed
- `gizzi orchestration send` accepts a team bot's address (`bot@team`) on a
  computer that isn't linked to allternit-api. Before, only the pane name
  worked there. The engine and the app also show that address for team
  bots, as `gizzi agents ps` already did.
- `gizzi agents harness list` works. Before, the engine rejected `list`.

## 2.2.0 (2026-10-06)

Gizzi now runs the Allternit Factory: teams of agents, workflows and a shared
workspace, from four commands. Terminals run on the Factory's pane engine.

### Added
- `gizzi agents`, `gizzi orchestration`, `gizzi workflows` and
  `gizzi workspace`: the Allternit Factory commands. They run the
  `allternit-factory` engine, which now installs next to `gizzi` (npm, brew
  and the release archives on macOS and Linux). Each command takes `--json`,
  and mutations take `--dry-run`. If the engine is missing, Gizzi says so
  with exit code 3 and tells you how to install it.
- `gizzi orchestration drain <to> [--all] [--dry-run]` delivers queued
  messages oldest first. A message settles only after a verified paste.
- `gizzi agents recover [bot] [--lead|--as-human]` relaunches an agent with
  its harness's resume flag. `gizzi agents down <target> [--rm-worktree]`
  stops one.
- Built-in workflow templates (`build-check-prove`, `fact-check`) are
  available in a fresh workspace.
- Prompt-cache countdown in the TUI and workspace.
- The terminal pet follows Desktop's pet on macOS.

### Changed
- Terminals and PTYs run on the Factory pane engine. The separate
  `allternit-mux` binary is gone.
- The old `ao-*` commands and the `allternit-rails` names are retired; see
  the migration page in the docs. `GIZZI_ENABLE_RAILS_PEER` still works for
  now, with a one-time notice. Use `ALLTERNIT_FACTORY_PEER` instead.
- Every model call is reported to the Allternit usage ledger. Turn
  guardrails and per-call output caps apply to every turn.
- MCP: Gizzi speaks MCP 2026-07-28 and every older revision. It now uses the
  official TypeScript SDK v2 (`@modelcontextprotocol/client`, `server` and
  `core` 2.3.1) in place of `@modelcontextprotocol/sdk` 1.x. Servers that
  answer `server/discover` get stateless requests. Older servers get the
  usual `initialize` session. The verdict is cached per server, and
  `gizzi mcp list` shows the protocol version. A new per-server `protocol`
  option (`auto` | `legacy` | `modern`) overrides detection.
- MCP OAuth: when the authorization server supports Client ID Metadata
  Documents, Gizzi identifies itself with
  `https://platform.allternit.com/oauth/gizzi-client.json` instead of
  registering a client. Dynamic client registration is the fallback. The
  callback's `iss` is checked against the expected issuer (RFC 9207).
- MCP tools merged from several servers come out in a stable order (servers
  by name, then tools by name), so name-collision suffixes don't change
  between runs.
- Gizzi's own MCP servers (the vault Lens server and others) answer both
  protocol eras.

## 2.1.9 (2026-09-30)

Gizzi now gates every CLI it drives, blocks risky network and credential
access by default, and serves its model pool to the rest of Allternit.

### Added
- Codex, Qwen, Kimi and Gemini run behind Allternit's permission gate.
  Codex and Qwen are checked through a hook before each tool call; Kimi and
  Gemini have their ACP permission requests answered by the gate. Plan mode
  stays read-only, and if the gate can't be reached the built-in safety
  floor decides instead of prompting.
- `GET /model-pool` (and `/model-pool/capabilities`) lists the models gizzi
  can reach, with what each can do and where it runs, so Allternit can route
  work without hard-coding vendors or model names.
- Context and tool-call compilers. They are off by default and run in
  shadow mode only: they record what they would have sent, without changing
  what the model sees.
- Tool calls append a receipt to the run's receipt chain, so a run's actions
  can be checked afterwards.

### Changed
- Guardrails are on by default. Requests to cloud metadata and link-local
  addresses are blocked, reading credential files needs to be declared by
  the policy (including through `<` input redirects), and every permission
  decision (allow, deny or unresolved) is recorded. A strict fence that also
  limits the environment passed to tools is available as an opt-in, and is
  always on for Agency runs.
- A bash command no mode can approve (for example `rm -rf ~`, `mkfs`, a
  force push to main) is refused even in bypass mode, and a configured deny
  rule now wins over bypass.

### Fixed
- Web fetches and MCP connector calls check where a hostname points before
  connecting, then connect to that checked address, so a DNS change between
  the check and the request can't redirect them to a private address.
- The ACP gate fails closed when a work item or its effects lack the gate,
  checks every file location and destination a change touches, and denies a
  hook that errors before reading its output.

## 2.1.8 (2026-09-29)

`npm install -g @allternit/gizzi-code` works again, and Allternit Cloud
usage limits wrap up like the others.

### Fixed
- The npm package installs. Every earlier npm release listed monorepo-only
  dependencies that the registry can't resolve, so `npm install -g` failed.
  Homebrew and the GitHub downloads were not affected.
- Allternit Cloud usage is read with your signed-in session, so the 95%
  wrap-up now applies to Allternit Cloud models too (it read as signed out).
- Subscription tools: an interrupted turn cancels the task it started
  instead of leaving it running, a task that's still starting shows as
  starting, and listing tools no longer stalls when the Sessions computer
  is unreachable.

## 2.1.7 (2026-09-29)

A screen laid out like Claude Code's with a Kimi-style header and footer,
usage limits that wrap up a turn instead of cutting it off, and subscription
tasks that always need a person's approval.

### Added
- Turns wrap up before a usage limit: at 95% of a limit the model gets a
  short wrap-up and a few more steps, then the session pauses as wrapped.
  At 80% the screen shows "Approaching usage limit", and the pet HUD shows
  the same limit states as the web app. Usage comes from Anthropic and Codex
  response headers and from Allternit Cloud's quota.
- Subscription tools: images through the `subscription` media lane, plus
  presentation, document and deep-research tools. A tool appears only when
  your account is entitled to it. Downloaded files are checked against
  their recorded checksum.

### Changed
- Anything that uses your subscription (a send prepared by an agent, a
  tool call, a provider's question) asks you first, in every permission
  mode, including bypass and auto. "Always" counts as once and is never
  saved. Only a person's signed-in session can start a subscription task.
- The screen is laid out like Claude Code's, with the prompt at the bottom
  of the window. Set `GIZZI_CODE_NO_FLICKER=0` for the old inline layout.
- The startup header is a rounded box, like Kimi Code's: Gizzi with the name,
  version and a /help hint, then Directory, Session and Model rows.
- The footer has two lines. The first is the permission mode and status
  items (open PR, notifications). The second, like Kimi Code's, shows the
  model and effort on the left and context-window use on the right
  ("context: 12% (24k/200k)").
- In terminals without inline images (Apple Terminal, tmux), the header
  Gizzi is the mascot in its own colors, eight columns by four rows: sand
  body, darker face panel, eyes, coral beacon and nose, hands, four legs.

### Fixed
- In 256-color terminals such as Apple Terminal, warm colors no longer turn
  pink: truecolor values now map to the nearest palette color.
- Messages created in the same millisecond come back in order.

## 2.1.6 (2026-09-29)

`gizzi login` on a Mac where Desktop is already signed in, and Claude CLI
replies that stream in full.

### Fixed
- `gizzi login` works on a Mac where Allternit Desktop is already signed in,
  on the Free plan too: the CLI and Desktop on one computer count as one
  runtime. On macOS gizzi now reports the Mac's fixed name (its
  LocalHostName), not the network-assigned one, which had made the platform
  take one Mac for two.
- When the platform refuses a sign-in after you approve it, `gizzi login`
  says why (for example "Active machine limit reached (1/1)") and where to
  manage your runtimes. It used to say "Sign-in was cancelled".
- Claude CLI replies stream as they're written and never lose text, and its
  tool results reach the session (no more "Tool execution aborted").
- CLI runs survive the launcher moving mid-session.
- Subscription models appear without a restart once a Sessions computer is
  bound, and a model id that repeats its provider name still resolves.

## 2.1.5 (2026-09-28)

`gizzi login` that finishes, replies that stream as they're written, and the
main chat pausing before usage limits instead of failing.

### Added
- The main chat pauses before usage limits, like sessions in the app: a
  turn cut off by a limit ("You've hit your session limit · resets 7:40pm")
  shows "⏸ Paused until 7:40 PM · Claude 5-hour limit · continues on its
  own" and continues by itself at the reset; a provider window at
  `limits.land_at` pauses before the next turn fails. `/resume-now`
  continues sooner, on the model with the most limit left when one is
  suggested. Sending a prompt yourself takes over.
- A pet bot with an image avatar shows that image in iTerm2, WezTerm,
  Ghostty and Kitty. Other terminals (Apple Terminal, tmux) still show
  Gizzi.
- After a conversation moves to a fresh context window, you can read the
  earlier one in the terminal, as in Desktop. In the pet HUD's Thread view,
  ↑ scrolls back and, past the rip, loads the earlier window in place. A
  bot chat opened from `/bots` after a handoff keeps the earlier window's
  last 50 messages above the rip; ctrl+o shows them. They stay out of the
  model's context, which starts from the checkpoint.
- `/fork <directive>` starts a background fork of the conversation that
  works on the directive and reports back when it's done.
- meta+j opens a terminal panel: a shell that keeps running between visits.
  meta+j inside it returns to gizzi. Needs tmux for the shell to persist.

### Changed
- Auto mode works with whichever model you choose, not only Claude on the
  Anthropic API. Its safety classifier runs on the same model, through that
  model's provider (OpenRouter, local servers). Reasoning is switched off
  for the check so it answers quickly; a reasoning model that can't switch
  it off gets one retry with room to answer. If the check fails, the action
  is blocked.
- Tool cards put the arguments beside the tool name, as in Claude Code:
  "Update(src/math.ts)" on one line with the orb.
- The spinner shows the elapsed time from the start, and the token count as
  soon as tokens arrive, instead of after 30 seconds.
- The startup header no longer leaves ten blank rows under it.
- Tool cards show the Allternit orb instead of "● done": it moves while the
  tool runs (searching, writing or working) and settles when it's done.
- Every turn ends with one line, "▞▪▚ Gizzi forged for 3.5s · model · …":
  the duration and the run stats are no longer printed twice.
- Bash permission checks parse the command into a syntax tree. Commands
  that can't be checked statically, such as `$(...)` or `eval`, ask first.
- Preferences and custom themes from the old `~/.config/gizzi` folder are
  copied into `~/.config/gizzi-code` once. The old folder isn't changed.

### Fixed
- `gizzi login` opens the approval page that works:
  `ai.allternit.com/pair`, signed in with the same account as Desktop. It
  used to open `platform.allternit.com/pair`, which has no approval page. You
  saw yourself signed in, nothing approved the code, and the terminal waited
  until the code expired. It no longer opens Desktop's approval page by
  default either, since that page can hang on "Checking your Allternit
  session…". Set `GIZZI_PAIR_VIA=desktop` to approve in Desktop.
- Replies now stream as they're written. Every web request, the model
  provider's included, went through the terminal app's internal relay,
  which waited for the whole response and returned it as text: a reply
  appeared in one piece at the end, and images and other binary downloads
  came back corrupted. Only requests to gizzi's own server use it now.
- With OpenRouter and other OpenAI-compatible providers, the spinner shows
  a model's reasoning live ("Reconciling… (7s · ↓ 192 tokens · thinking)").
  The reasoning was dropped before, and on some servers it could have
  appeared in the reply.
- `gizzi login` can now be approved in Allternit Desktop: Desktop asks
  "Sign in gizzi on this Mac?" and approves with your account. Before, its
  approval window stayed on "Checking your Allternit session…". When Desktop
  can't approve, the page opens in your browser instead.
- An expired or cancelled sign-in prints one line ("The code expired before
  it was approved. Run `gizzi login` again.") instead of an error and a
  stack trace, and names the command you ran.
- The mesh auth key was passed on the command line, where any local user
  could read it. It now reaches mesh-node through its environment and
  `tailscale up` through a private file.
- When the mesh sidecar failed, falling back to tailscale could hang for
  about five seconds.
- The terminal panel's shell kept running after gizzi was killed or
  crashed. It now closes whenever gizzi exits.
- After returning from an external editor or shell, most of the screen
  stayed blank until ctrl+l.
- The model picker never listed discovered local and subprocess models: it
  loaded the discovery module from a wrong path.
- Setting `USER_TYPE=ant` crashed the model picker and the system prompt.

## 2.1.4 (2026-09-28)

Claude Code's interactive features working with any provider, your
Allternit bots in the terminal, and conversations that survive full context
windows and usage limits.

### Added
- A new startup header: the GIZZI CODE mark and wordmark as images in
  iTerm2, WezTerm, Ghostty and Kitty, and drawn in text in Apple Terminal
  and tmux, with the version, model and folder beside it.
- `/pet`: your Allternit bot as a terminal pet beside the prompt, the same
  bot the Desktop pet wears (Gizzi by default). Open it with `/pet`, or ↓
  then Enter, to get a small HUD: the bot's standing thread (the same one
  Desktop shows), an incognito ask that's never saved (works offline on
  gizzi's model), and a bot picker that also switches the Desktop pet.
  Signed-in features use `gizzi login`. `/pet pat`, `/pet mute`, `/pet unmute`.
- Context handoff: a conversation past 70% of its model's window moves to a
  fresh, linked window seeded with a checkpoint, between turns or before a
  switch to a smaller-window model. The terminal draws it as the rip
  ("Fresh context · 10:02 PM · context was getting full"), in the main chat,
  bot chats opened from `/bots`, and the pet HUD.
- Usage limits: a session about to hit a provider limit, or that just hit
  one, pauses instead of failing and resumes when the limit resets
  ("Paused until 7:40 PM · Claude 5-hour limit · resumes on its own").
  `limits.fallback` can suggest, or switch to, the model with the most limit
  left.
- Tools for the app's side panes: `pane_browser` acts on the page in the
  browser pane, and `pane_artifact` reads and edits the document open in the
  artifact pane.
- Ctrl+R opens a searchable prompt-history picker.
- Scheduled prompts: the CronCreate, CronDelete and CronList tools run a
  prompt on a cron schedule for the rest of the session.
- A recap of the session when you come back to the terminal after being away.
- Auto permission mode: a classifier approves safe actions and blocks
  destructive ones, with a reason. Offered for Claude models called directly
  through Anthropic.
- Memory extraction, message actions, quick open, an Auto option in `/theme`,
  ultrathink, token budgets, rich MCP output, clipboard image paste, hook
  prompts, compaction reminders, and the Explore and Plan agents.
- Connectors switched off in the app's + menu can't run actions that turn.

### Fixed
- Interactive-only features (`/context`, file history, memory extraction)
  were silently off in the TUI.
- Bash permission checks failed outside bypass mode.
- Background model calls (recap, compaction, memory, pet) failed with "Not
  logged in" when the model came from another provider. They now use the
  same provider as the main conversation.
- `small_model` in gizzi.json was ignored. Background calls use it when its
  provider has a key, and otherwise fall back to the main model.
- One Claude Code plugin command with frontmatter strict YAML rejects (such
  as `argument-hint: [system] [--source <path>]`) stopped every plugin from
  loading. gizzi now reads it as Claude Code does, and skips any file it
  still can't parse.
- When the pet spoke, its speech bubble drew over the prompt dividers and
  footer for several seconds, with footer text showing through the bubble.
  The layout engine reused cached sizes without re-positioning children;
  the prompt now narrows to make room as soon as the bubble appears.
- A failed production build no longer leaves `bunfig.toml` deleted.
- Pressing ctrl+o (the transcript view) crashed the whole TUI.
- Diffs and highlighted files used 24-bit color even in terminals that
  can't show it. They follow the terminal's color depth now, with Claude
  Code's diff gutter and prompt wrapping.
- The terminal pet could look bent, with rows shifted one cell sideways.
- Helper processes gizzi starts (mesh-node, tailscaled, cloudflared,
  allternit-mux) no longer outlive it, and a stray pipe close no longer
  stops a helper that is still in use.
- `/pet` hung when the small model couldn't be reached. It now falls back to
  an offline name after 15 seconds, and pet reactions give up on time too.

## 2.1.3 (2026-09-26)

Color in every terminal, gizzi's own config file, and build traceability.

### Fixed
- The TUI rendered gray in Apple Terminal (macOS 14 and earlier): gizzi sent
  24-bit color to every terminal. Color depth now follows the terminal's
  capabilities — 24-bit where supported, 256 colors in Apple Terminal before
  macOS 26, 16 colors for basic terminals.
- The permission-mode hint in the footer (`⏵⏵ bypass permissions on …`) is no
  longer cut off; the cwd/model/context badges shorten first.
- "Not logged in · Run /login" no longer shows when the model is from another
  provider (`openrouter/…`, `kimi-cli/…`, `local-mlx/…`).
- Sidecar `serve`/`fabric-worker` processes and MCP stdio servers no longer
  outlive the process that started them.
- Glob and Grep failed in installed builds (the binary re-launched itself
  looking for an embedded ripgrep it doesn't have). gizzi now uses the
  ripgrep shipped next to it (Desktop, npm) or `rg` on PATH (Homebrew
  installs it as a dependency).

### Changed
- gizzi keeps its global config (theme, onboarding, project trust, model) in
  `~/.gizzi/.config.json` (or `$GIZZI_CONFIG_DIR/.config.json`) instead of
  sharing Claude Code's `~/.claude.json`. The first launch after upgrading
  starts from defaults: pick your model again with `/model`.
- Welcome box uses theme colors: coral border and wordmark, ink mascot with
  coral accents (was a fixed sand color).
- Production binaries embed the commit they were built from
  (`GIZZI_BUILD_SHA`).

## 2.0.9 (2026-09-14)

Grok-style agent dashboard and session-info polish.

### Added
- `/dashboard` (aliases `/agents-dashboard`, `/sessions`, keybind Ctrl+\):
  full-screen agent dashboard. Dispatch top-level sessions from the input
  box, watch state dots (working / awaiting input / done / failed), peek the
  last response inline and reply (replies queue to running sessions), open a
  transcript details view (`v`) — full transcript rendered by the real
  Messages component (markdown, thinking blocks, tool chrome), scrollable
  (↑/↓, Ctrl+U/D, g/G) with live sticky tail, not a text excerpt — search
  (`/`, prefixes `a:` activity,
  `s:` state, `#` id), group by state or directory (Ctrl+G), rename (`r`),
  pin (`p`), reorder (Shift+↑/↓), stop/remove (`x`). Pin and order persist
  under the `dashboard` config key.
- `/status` gains `/info` and `/session-info` aliases plus Auth method and
  Turns rows; session id copy (`c`) and whole-block copy (`y`) in the
  Settings → Status tab.
- `/settings` Config tab: Effort row (low/medium/high/max).

### Changed
- Dashboard rows show an animated spinner while a session is working
  (was a static glyph), the peek panel renders the real permission
  request inline so tool prompts can be answered without leaving the
  dashboard (number keys 1-9 pick the option), and the main-session row
  now reflects live state (working / needs-input) instead of always
  reading idle.

### Fixed
- Shrinking lines no longer leave stale trailing characters ("ghosts") on
  screen. Root cause: the non-TTY full-frame serializer (`renderFullFrame`,
  used whenever stdout is piped, e.g. `gizzi | tee` — stdin still comes
  from /dev/tty so the session stays interactive) emitted trimEnd'd rows
  with no per-row erase, and alt-screen frames re-land on the same region
  every render, so cells past a shrunken row kept whatever an earlier,
  longer frame wrote. Every row now ends with erase-to-EOL. Defense in
  depth: the TTY diff path also sweeps each changed row and emits
  erase-to-EOL when the painted extent shrinks (no per-frame full clear).

## 2.0.7 — 2026-09-06

### Added
- **Native sessions** (alias `/cli-session`): pick up where any CLI coding agent
  left off. Read-only catalog of 27 native harness stores (Claude Code, Gizzi,
  Codex, Grok, Kimi, Qwen, OpenCode, Copilot, Cursor, Aider, Gemini, and more):
  `/native list` / `/native <harness>`, `/native harnesses`. `/native pickup
  <harness> <id>` snapshots a native session into a new Gizzi session with a
  first-class `source_ref` — the origin file is never modified, and fetched
  origin turns arrive as inert history. `/native fetch` pulls later origin
  turns into `session_source_event` without rewriting Allternit turns.
  `/native export [ses_id] [harness]` writes a **new** native session (refuses
  to overwrite the origin). Also exposed over HTTP at `/v1/native-session/*`
  and in the web/desktop session picker.

### Changed
- First-run onboarding always auto-picks the default brain instead of
  prompting: Allternit Cloud on paid Plus/Super/Ultra plans, otherwise the
  first installed CLI. Same logic as `gizzi onboarding --defaults`; change
  anytime with `/model`.

### Fixed
- `gizzi auto` no longer fails to load in bundled builds: the
  `TRANSCRIPT_CLASSIFIER` bundle feature was being queried inside an arrow
  return and a getter (illegal for Bun's `feature()` macro), which broke
  the command module and the test preload graph.
- `bun run typecheck` is clean again repo-wide: the native-sessions catalog
  re-exported `HARNESS_BY_ID` without importing it (TS2552).

## 2.0.6 — 2026-09-06

Fixes a hard TUI crash on any surface that renders a syntax-highlighted
diff — reported via `/theme`, but file-edit permission previews share the
same component:

    TypeError: new ColorDiff(...).render is not a function

The vendored TypeScript port of color-diff-napi had only implemented the
color-math API, so the fast render path was a guaranteed crash. The port
now renders for real.

### Fixed
- `/theme` and diff previews no longer crash: the color-diff TS shim
  accepts the diff-render constructor and `ColorFile` construction used by
  `HighlightedCode` (file-write permission previews), and both `render()`
  calls are guarded so any future shim drift degrades to the fallback
  renderer instead of killing the TUI.

### Added
- Real syntax highlighting in the compiled binary: a pure-TS tokenizer
  (ts/js/py/go/rust/java/c/ruby/php/shell/json/css/html/markdown/config/
  sql), theme-aware diff backgrounds (incl. daltonized + ansi themes),
  line-number gutters, and width wrapping. The theme picker footer now
  names the active syntax theme.

## 2.0.5 — 2026-09-05

`/model` lists Allternit Cloud first, then installed CLIs, then local.
npm publish verify downloads with `npm pack` so registry blob lag cannot
fail a release that already published.

### Changed
- `/model` and `gizzi models` group brains: Allternit Cloud, CLI, local.

### Fixed
- Publish verify used anonymous curl of the npm tarball; metadata could
  appear minutes before the blob (2.0.2 and 2.0.4). Verify now uses
  `npm pack` with exponential backoff.

## 2.0.4 — 2026-09-05

Non-interactive first-run setup. `gizzi onboarding --defaults` picks an
installed CLI brain (or Allternit Cloud on a paid sub) without a TTY.

### Added
- `gizzi onboarding --defaults` — telemetry on, auth skipped, auto brain.

## 2.0.3 — 2026-09-05

Session children no longer survive close. Installed CLI brains (including
Grok) work without an Allternit API key. A Plus/Super/Ultra subscription
auto-defaults the brain to Allternit Cloud.

### Fixed
- Sidecar, CLI, shell, mux, and computer-use children are tracked and
  reaped on SIGINT/SIGTERM/SIGHUP/exit instead of detaching+unrefing.
- Desktop quit kills the gizzi process tree and stops the always-on daemon.
- `gizzi exec -m grok/default` crashed with `Auth.profilesForProvider is
  not a function`. Subprocess CLIs are treated as already-authed.
- Grok ACP spawn uses `--no-leader` so it does not attach to a parent TUI.

### Added
- First-run onboarding can pick an installed CLI as the default brain.
- Paid Plus/Super/Ultra (from `/api/v1/billing/subscription`) auto-sets
  `allternit/<cloud-model>` unless `/model` is pinned (`model_auto: false`).

## 2.0.2 — 2026-09-05

Windows is a supported platform. Credentials use DPAPI (CurrentUser) instead
of a plaintext file. Windows install paths: PowerShell installer, Scoop, winget.

### Changed
- Windows secure storage: DPAPI `ProtectedData` CurrentUser, with the
  existing plaintext file as last-resort fallback.
- Removed the boot-time “experimental / unsupported” Windows warning.
- Platform support table lists Windows as supported.

## 2.0.1 — 2026-09-05

Distribution completeness. Product naming is Allternit-only on the first-party
path. GitHub Release assets ship alongside npm so curl/Homebrew/Scoop can
install the same version.

### Changed
- Drop shipped Bedrock `anthropic.claude-*` model IDs.
- Product-owned Anthropic identifiers, first-party hosts, and remaining
  `x-claude-*` headers renamed to Allternit. Third-party npm names, models.dev
  provider id `"anthropic"`, Claude model IDs, and leftover-detect of upstream
  installs remain.
- npm publish also cuts a GitHub Release (`gizzi-code/v*`) with version-named
  tar.gz/zip assets and `checksums.txt`.
- Installer, Homebrew, Scoop, Chocolatey, Arch, RPM, and winget manifests
  point at `gizzi-code/v<version>` and try the unprefixed tag as fallback.

## 2.0.0 — 2026-09-04

Breaking naming purge. `CLAUDE_CODE_*` environment variables are no longer
read. Use `GIZZI_*` (same suffix). There is no fallback window.

### Breaking
- Env vars: `CLAUDE_CODE_X` → `GIZZI_X` with zero legacy fallback.
  `readGizziEnv` / `setGizziEnv` touch only the `GIZZI_` form.
- Product copy, docs, and feedback URLs no longer say "Claude Code".
- Hint protocol tag is `<gizzi-hint />` (`<claude-code-hint />` still parsed).

### Changed
- npm distribution is now cross-platform: the launcher shim
  (bin/gizzi.js) resolves the binary from a bundled dist/ or from the
  optional platform packages `@allternit/gizzi-code-<platform>-<arch>`
  (darwin-arm64, darwin-x64, linux-arm64, linux-x64, win32-x64), which are
  built per-platform in CI and published alongside the main package.
  `npm install -g @allternit/gizzi-code` now yields a working CLI on every
  supported platform.
- User-visible Claude/Anthropic fork traces removed: system-prompt presets,
  built-in agent prompts, TUI strings, and config-dir defaults are
  Gizzi-branded (`~/.gizzi` first, `~/.claude` retained as read-only
  legacy fallback). Model names and provider-genuine text (Anthropic API
  auth, wire protocol) are unchanged. See `docs/anthropic-allowlist.md`.
- Windows is now explicitly labeled experimental/unsupported (macOS primary,
  Linux supported). The CLI prints a one-line stderr warning on boot on
  win32: no secure credential store — credentials fall back to a
  permission-hardened local file.
- Shell profile edits are marker-disciplined: the installer writes PATH
  lines between `# gizzi-code begin` / `# gizzi-code end`, and the
  uninstaller removes only that block. Profiles without markers are left
  untouched (with a warning) instead of being rewritten line-by-line.
- install.ps1: exact semicolon-delimited User PATH comparison, an explicit
  note when using the x64 build on ARM64, and a clear error under a
  Restricted execution policy.

### Docs
- README "Platform support" section; mirrored one-liner in
  docs/TROUBLESHOOTING.md.

## 1.0.2 — 2026-09-04

Production-readiness release.

### Fixed
- `gizzi exec` and other one-shot commands hanging forever after completing
  (background runtime handles held the event loop).
- Production build crash (`import type` in db.ts) and bundler syntax errors.
- SSRF in the web proxy (redirect chasing, DNS rebinding, CGNAT range).
- Dead cloud defaults repointed to api.allternit.com / headscale.allternit.com.
- Installer scripts (curl | bash, PowerShell) — tag parsing, asset names,
  checksum verification; proven against a live release.
- `gizzi upgrade` version check and npm package targeting.

### Security
- Committed Clerk test key removed; gitleaks CI gate added (rotate any
  previously committed keys).
- Hardcoded dev-token acceptance removed from the platform auth server and
  cloud-api (operator-configured escape hatch defaults off and refuses in
  production).
- Token storage moved to sha256 (cloud-api); scoped `alt_` API tokens.
- `gizzi api-keys` command with durability heuristics (durable `alt_` keys vs
  short-lived Clerk JWTs).

### Added
- CI quality gates on release workflows (typecheck + smoke suite + built
  binary smoke).
- `gizzi api-keys list/set/remove`.
- Centralized cloud/gateway URL constants (single flip point for the Backend B
  public deploy).
- PG migration runner in cloud-api.
- cron automation and vault test coverage; dist-staleness preflight.

## 0.2.3 and earlier

Early development releases. See git history.
