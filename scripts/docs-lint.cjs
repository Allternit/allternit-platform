#!/usr/bin/env node
/**
 * Docs linter for the Allternit Mintlify docs site.
 *
 * - Ensures docs.json navigation references only existing .mdx files.
 * - Ensures every .mdx file under surfaces/docs is referenced in docs.json.
 * - Checks local Markdown links inside surfaces/docs.
 * - Runs the Mintlify build validator.
 * - Flags competitor names that should not appear in public docs.
 */

const fs = require('fs');
const path = require('path');
const { execSync } = require('child_process');

const ROOT = path.resolve(__dirname, '..');
const DOCS_DIR = path.join(ROOT, 'surfaces', 'docs');
const DOCS_JSON = path.join(DOCS_DIR, 'docs.json');
const BUILD_SCRIPT = path.join(DOCS_DIR, 'scripts', 'build.cjs');

const COMPETITOR_NAMES = /\b(anthropic|claude|openai|codex|chatgpt|gpt-4|gpt-4o|kimi|moonshot)\b/i;

let failed = false;

function fail(message) {
  failed = true;
  process.stderr.write(`FAIL: ${message}\n`);
}

function pass(message) {
  process.stdout.write(`PASS: ${message}\n`);
}

function collectStrings(obj, out = new Set()) {
  if (Array.isArray(obj)) {
    obj.forEach((item) => collectStrings(item, out));
  } else if (obj && typeof obj === 'object') {
    Object.values(obj).forEach((value) => collectStrings(value, out));
  } else if (typeof obj === 'string') {
    out.add(obj);
  }
  return out;
}

// Folders `.mintignore` keeps out of the build (unpublished drafts) are not
// public docs: no navigation entry, no public-docs wording rules.
const MINT_IGNORED = (() => {
  try {
    return fs
      .readFileSync(path.join(DOCS_DIR, '.mintignore'), 'utf8')
      .split('\n')
      .map((l) => l.trim())
      .filter((l) => l && !l.startsWith('#'))
      .map((l) => path.join(DOCS_DIR, l.replace(/\/$/, '')));
  } catch {
    return [];
  }
})();

function collectMdxFiles(dir) {
  const results = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (MINT_IGNORED.includes(full)) continue;
    if (entry.isDirectory()) {
      results.push(...collectMdxFiles(full));
    } else if (entry.name.endsWith('.mdx')) {
      results.push(full);
    }
  }
  return results;
}

// 1. docs.json is valid JSON.
let docs;
try {
  docs = JSON.parse(fs.readFileSync(DOCS_JSON, 'utf8'));
  pass('docs.json is valid JSON');
} catch (error) {
  fail(`docs.json parse error: ${error.message}`);
  process.exit(1);
}

// 2. Navigation references map to existing .mdx files.
const navStrings = [...collectStrings(docs.navigation)];
const existingMdx = new Set(
  collectMdxFiles(DOCS_DIR).map((f) => path.relative(DOCS_DIR, f).replace(/\.mdx$/, ''))
);
const referenced = new Set(
  navStrings.filter((s) => s && !s.startsWith('http') && !s.startsWith('mailto:'))
);

// 2. Navigation references map to existing .mdx files.
// Nav icons are asset paths (e.g. /icons/play.svg), not pages: check the file exists instead.
// OpenAPI specs named by an `openapi` group (e.g. api-reference/platform-v1.yaml) are files too.
const isAsset = (s) => /\.(svg|png|jpe?g|webp|gif|ya?ml|json)$/i.test(s);
for (const asset of [...referenced].filter(isAsset)) {
  if (!fs.existsSync(path.join(DOCS_DIR, asset.replace(/^\//, '')))) fail(`docs.json references missing asset: ${asset}`);
}
const orphanPages = [...referenced].filter((page) => page.includes('/') && !isAsset(page) && !existingMdx.has(page));
for (const page of orphanPages) {
  fail(`docs.json references missing page: ${page}`);
}
if (orphanPages.length === 0) {
  pass('all docs.json navigation pages exist');
}

// 3. Every .mdx file is referenced in docs.json.
for (const file of existingMdx) {
  if (!referenced.has(file)) {
    fail(`MDX file not in docs.json navigation: ${file}.mdx`);
  }
}
if ([...existingMdx].every((f) => referenced.has(f))) {
  pass('all MDX files are referenced in docs.json');
}

// 4. Check local markdown links.
const linkPattern = /\[([^\]]+)\]\(([^)]+)\)/g;
for (const mdxPath of collectMdxFiles(DOCS_DIR)) {
  const text = fs.readFileSync(mdxPath, 'utf8');
  let match;
  while ((match = linkPattern.exec(text)) !== null) {
    const raw = match[2];
    if (
      raw.startsWith('http://') ||
      raw.startsWith('https://') ||
      raw.startsWith('mailto:') ||
      raw.startsWith('#') ||
      raw.startsWith('/')
    ) {
      continue;
    }
    const target = raw.split('#')[0];
    if (!target) continue;
    const resolved = path.resolve(path.dirname(mdxPath), target);
    if (!fs.existsSync(resolved)) {
      fail(`broken link in ${path.relative(ROOT, mdxPath)}: ${raw}`);
    }
  }
}
pass('all local markdown links resolve');

// 5. Flag competitor names in public docs.
for (const mdxPath of collectMdxFiles(DOCS_DIR)) {
  const text = fs.readFileSync(mdxPath, 'utf8');
  const lines = text.split('\n');
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (COMPETITOR_NAMES.test(line)) {
      // These integration pages name supported vendor runtimes, MCP clients, provider
      // model ids and their authorization boundaries; retain the actual product names.
      if (['api/activity.mdx', 'api/bot-abilities.mdx', 'api/phone-messages.mdx',
        'api/runtime-sessions.mdx', 'cli/mcp.mdx', 'guides/iphone-native-bridge.mdx',
        'guides/team-board.mdx', 'guides/vendor-bot-cards.mdx',
        'operations/company-admin.mdx', 'tools/allternit-driver.mdx']
        .some((p) => mdxPath === path.join(DOCS_DIR, p))) continue;
      // Generation setup and failure examples quote the actual supported provider labels.
      if (['guides/artifact-modes.mdx', 'guides/agent-steps.mdx', 'guides/image-generation.mdx', 'dev/aci-image-jobs.mdx', 'api/generation-progress.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Allow the OpenAI migration guide to mention OpenAI in the title/body.
      if (mdxPath.endsWith('guides/openai-migration.mdx')) continue;
      // Native session pickup names the other CLIs; that page is the catalog.
      if (mdxPath.endsWith('cli/native-sessions.mdx')) continue;
      if (mdxPath.endsWith('cli/session.mdx')) continue;
      // Teleport moves a live Claude or Codex session; the guide and API name the harness and its files.
      if (['code/teleport.mdx', 'api/teleports.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // CLI brain pages name the subscription CLIs and their model ids (claude-cli/…, codex-cli/…).
      if (['cli/models.mdx', 'cli/output.mdx', 'cli/keyboard-shortcuts.mdx', 'cli/continue-anywhere.mdx', 'architecture/live-terminal-sessions.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Project Delegate names its worker kinds: terminal agents and vendor agents by their CLI or vendor.
      if (['guides/project-delegate.mdx', 'guides/project-coordination.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Factory swarms and commands run named CLI agents as workers.
      if (['factory/swarms.mdx', 'factory/commands.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // The chat composer explains which installed CLI brains ask questions with the same card.
      if (mdxPath.endsWith('guides/chat-composer.mdx')) continue;
      // Subscription setup and its workflow index must name the supported providers.
      if (mdxPath.endsWith('surfaces/subscriptions.mdx')) continue;
      // Always-on bots explains fallback brains with real provider/model ids.
      if (mdxPath.endsWith('guides/always-on-bots.mdx')) continue;
      // The iPhone app guide names the vendor bots it connects, the CLI sessions it continues and the apps MCP servers come from.
      if (mdxPath.endsWith('guides/iphone-app.mdx')) continue;
      // The Android app guide mirrors the iPhone guide: same vendor bots, CLI sessions and model labels.
      if (mdxPath.endsWith('guides/android-app.mdx')) continue;
      // First-run setup and the sign-in screen name the subscription brains and vendor bots people can connect.
      if (['guides/first-run-setup.mdx', 'architecture/first-run-setup.mdx', 'surfaces/sign-in.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // The bot setup picker (and the Meet your bots card that hosts it) names the vendor bots it connects and quotes their on-screen labels.
      if (['guides/bot-setup-picker.mdx', 'architecture/bot-setup-picker.mdx', 'guides/meet-your-bots.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Runtime task visibility and the local vendor catalog describe named CLI integrations.
      if (['surfaces/native-agent.mdx', 'guides/local-connected-bots.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Subagents and the CLI configuration page document how each brain (Claude Code, Codex) gets the subagent catalog.
      if (['cli/configuration.mdx', 'guides/subagents.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Tree process protection/hook paths and subagent evals document the
      // installed CLI integrations by their actual commands and log formats.
      if (['factory/trees.mdx', 'guides/subagent-evals.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Bot isolation documents provider-specific CLI flags, config paths and login behavior.
      if (mdxPath.endsWith('surfaces/bots.mdx')) continue;
      if (mdxPath.endsWith('guides/subscriptions.mdx')) continue;
      // The subscription gateway API reference names supported providers and routing IDs.
      if (mdxPath.endsWith('api/subscription-gateway.mdx')) continue;
      // The providers API reference uses provider routing ids (claude-cli, codex-cli) and shows
      // each CLI's real sign-in output for one-click install and sign-in.
      if (mdxPath.endsWith('api/providers.mdx')) continue;
      // Funding operations documents the actual upstream providers, model ids and request options.
      if (mdxPath.endsWith('operations/upstream-funding.mdx')) continue;
      // Vendor-bot pages must name the vendors whose bots and connectors they cover.
      if (['guides/bot-phone.mdx', 'guides/keep-connected-bots-online.mdx', 'guides/connected-bots-on-the-phone.mdx', 'guides/connected-bots-use-your-phone.mdx', 'guides/how-connected-bots-connect.mdx', 'guides/allternit-bot-cli.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      if (mdxPath.endsWith('guides/platform-workflows.mdx')) continue;
      // Phone Link drives the vendor AI apps signed in on the user's own phone; it has to name them.
      if (mdxPath.endsWith('guides/phone-link.mdx')) continue;
      // Vendor bots connect to named vendor accounts; photo avatars run on the
      // named subscription/key lanes and quote their on-screen button labels.
      if (mdxPath.endsWith('guides/connected-bots.mdx')) continue;
      if (mdxPath.endsWith('guides/bot-avatars.mdx')) continue;
      // Customize's import paths name the tools agents and instructions come from (Claude Code, Codex, CLAUDE.md, AGENTS.md).
      if (mdxPath.endsWith('guides/customize.mdx')) continue;
      // Workspace files lists the exact folders the runtime's path scope allows or refuses, including other agent CLIs' dot-folders.
      if (mdxPath.endsWith('api/workspace-files.mdx')) continue;
      // Porting an MCP App from another host has to name that host and its globals.
      if (mdxPath.endsWith('plugins/guides/porting.mdx')) continue;
      // Connecting AI apps (approvals, MCP Events subscriptions) has to name the apps people connect.
      if (['guides/connected-apps.mdx', 'guides/mcp-events.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // The Allternit Factory runs bots on named harnesses and vendor accounts (and sends text
      // into their panes, matching each harness's own paste placeholder); these pages
      // and the generated contract reference have to name which ones (binding badges, harness ids).
      if (['factory/agents.mdx', 'factory/overview.mdx', 'factory/orchestration.mdx', 'factory/api-reference.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Memory Drive is shared with other agents (install steps for Claude Code, Codex, their
      // session ids), and hosted agents name provider/model ids; these pages have to name them.
      if (['guides/memory-drive.mdx', 'core/memory-drive.mdx', 'cli/memory.mdx', 'api/platform/agents.mdx', 'api/memory-drive.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // A project's own model key is set per provider (`PUT /v1/model_keys/anthropic`); the
      // conversations billing note and the SDK examples have to name that provider id.
      if (['api/platform/conversations.mdx', 'api/platform/sdks/python.mdx', 'api/platform/sdks/typescript.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Skills load from each CLI's real config directories; the page has to name those paths.
      if (mdxPath.endsWith('core/skills.mdx')) continue;
      // The computer toolset absorbs each model family's native computer-use tool and the hosted
      // driver plugs into those SDKs, so these pages have to name the providers and SDK classes.
      if (['api/platform/hosted-computers.mdx', 'tools/computer-toolset.mdx', 'tools/computer-use.mdx', 'core/computer-use-engine.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Release notes describe those same import/share features by the apps' names.
      if (mdxPath.endsWith('release-notes.mdx')) continue;
      // Provider env vars (OPENAI_API_KEY etc.) are configuration, not endorsement.
      if (mdxPath.endsWith('tools/open-notebook.mdx')) continue;
      // Connections lists the AI apps it reads on a linked phone, and the context window
      // page explains how each brain's own /context or session record is read.
      // Use your plan names each AI plan and which work with no computer; add-a-connection names the key providers.
      if (['guides/connections.mdx', 'api/connections.mdx', 'surfaces/context-window.mdx', 'guides/use-your-plan.mdx', 'build-on-allternit/add-a-connection.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Agent steps reads each CLI brain's own task tools and web-search output, so it names them.
      if (mdxPath.endsWith('guides/agent-steps.mdx')) continue;
      // Progress and response parts map each brain's own plan, citation and search events, so they name them.
      if (['guides/progress-pane.mdx', 'guides/response-parts.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Live sessions, delivery and the team roster list the CLI sessions they reach by name and their session addresses.
      if (['guides/live-sessions.mdx', 'guides/live-session-delivery.mdx', 'guides/team-roster.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Connecting a vendor from chat and picking a worker bot's brain name the catalog vendors and their sign-in flows.
      if (['guides/connect-from-chat.mdx', 'guides/worker-bots.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // The phone add-ons ship as a Claude Code plugin and a Codex skill, and the MCP servers page
      // points to them; both have to name those clients and their install commands.
      if (['api/platform/sdks/claude-code-codex.mdx', 'api/mcp-servers.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // The chat bridge reads `.claude/CLAUDE.md` by name; the Skills note names Claude CLI brains and their own skills.
      if (['api/bot-hub.mdx', 'guides/memory-and-learning.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Voice: bring-your-own-key voice names the two providers whose keys people connect (OpenAI, ElevenLabs), including the saved-key API.
      if (['guides/voice.mdx', 'surfaces/voice.mdx', 'api/voice-tickets.mdx', 'api/voice-keys.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Self-Hosted Agents: the customer picks their own model provider, so these pages name the
      // supported providers, their settings ids (`provider: anthropic`) and example model_map keys.
      if (['self-hosted/configuration.mdx', 'self-hosted/models.mdx', 'self-hosted/networking.mdx', 'self-hosted/operations.mdx', 'self-hosted/overview.mdx', 'self-hosted/quickstart.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // POST /v1/messages is a compatibility endpoint: the page has to name the request shape it accepts so SDK users can point at it.
      if (mdxPath.endsWith('api/platform/messages.mdx')) continue;
      // Managed connector auth: the connector gateway guide gives each AI app's setup steps, and the managed-auth pages name the outside issuers (Claude orgs) people trust.
      if (['guides/connectors-in-other-apps.mdx', 'guides/connectors.mdx', 'guides/managed-authorization.mdx', 'security/allternit-idjag-issuer.mdx', 'security/trusting-outside-issuers.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Brain runner ops: each box runs the named vendor programs unmodified, so the page lists their versions, sign-in commands and allowed domains.
      if (mdxPath.endsWith('operations/brain-runner.mdx')) continue;
      // Linking a Claude organization (Anthropic Linked billing) is that integration: the guide and ops page name the provider, its routes and error codes; external keys links to that guide by its path.
      if (['guides/claude-organization.mdx', 'operations/claude-linked-billing.mdx', 'admin/external-keys.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Harness & Bots 2.0: runtimes are the coding CLIs themselves (Claude Code, Codex, Antigravity…), so the
      // runtime registry, picker, runtime views, system layers and bot/runtime CLI pages name them and their brains.
      if (['api/runtimes.mdx', 'build-on-allternit/add-a-runtime.mdx', 'cli/runtime.mdx', 'cli/bot.mdx', 'concepts/agent-model.mdx', 'concepts/control-layer.mdx', 'concepts/system-layers.mdx', 'guides/agent-card.mdx', 'guides/brains-and-access.mdx', 'guides/runtime-views.mdx', 'guides/runtimes.mdx', 'architecture.mdx', 'api/agent-sessions.mdx', 'byoc/managed-agents.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Terminal workspace: tabs take the coding agent's name, and the resume/fork table lists each CLI's own commands.
      if (['code/terminal-and-prompt.mdx', 'code/on-a-phone.mdx', 'api/terminal.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Guard's model picker lists the detected CLI brains and their source ids by name.
      if (mdxPath.endsWith('guides/guard.mdx')) continue;
      // gizzi connect names the plans it signs in to (ChatGPT direct sign-in, plan rows).
      if (mdxPath.endsWith('cli/connect.mdx')) continue;
      // Picker catalog and Start anywhere name runtime ids (codex, claude) as the real values of runtime/agent fields and flags;
      // session start does the same in its terminal payload. The catalog guide lists the CLI catalog and the Git/Import sources by name;
      // usage and billing names the ChatGPT/Claude sign-ins listed under the bars; open-lane upstreams names the OpenAI-compatible API it serves.
      if (['architecture/picker-catalog.mdx', 'architecture/session-start.mdx', 'guides/catalog.mdx', 'guides/start-anywhere.mdx', 'guides/usage-and-billing.mdx', 'operations/open-lane-upstreams.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      // Catalog compatibility docs quote upstream manifest paths, attribution and vendor config files.
      if (['api/catalog.mdx', 'cli/plugin.mdx', 'dev/catalog-contract.mdx'].some((p) => mdxPath.endsWith(p))) continue;
      fail(
        `competitor mention in ${path.relative(ROOT, mdxPath)}:${i + 1}: ${line.trim()}`
      );
    }
  }
}
pass('no competitor mentions outside provider integration references');

// 6. Run Mintlify build validator.
try {
  execSync(`node ${JSON.stringify(BUILD_SCRIPT)}`, { cwd: ROOT, stdio: 'inherit' });
  pass('Mintlify build validation passed');
} catch (error) {
  fail('Mintlify build validation failed');
}

if (failed) {
  process.exit(1);
}
process.stdout.write('\nDocs lint passed.\n');
