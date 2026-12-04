// meta-muse-web adapter manifest (AdapterManifest + `agent` section). Lane ui_bridge, guarantee best_effort, mode linked:
// Allternit drives the user's own signed-in Muse web session (Meta's personal agent). OFFLINE ONLY: origins, login URL and
// selectors are UNVERIFIED (see selectors.ts); the dedicated Chrome profile is the user's, never ours.
import { adapterManifestSchema, agentCapabilityManifestSchema, type AdapterManifest } from "@allternit/subscription-fabric-contracts";
import { ENTRY_ORIGINS, ENTRY_URL, SELECTORS_VERSION } from "./selectors.js";

export const ADAPTER_ID = "meta-muse-web"; // matches gateway-catalog.json profile `meta-web` (adapterPending: true, #3612)
export const AGENT_ID = "meta-muse";
export const APP_NAME = "Muse";

export const TERMS_WARNING =
  "Muse is driven through its website in a browser on your machine, using your own signed-in Meta account. This is not an " +
  "official API (Meta publishes none for sending tasks to Muse): it can break when Muse changes, is paced to look like normal " +
  "use, and may be limited or blocked under Meta's terms or your plan's allowance. Allternit never sees your password or " +
  "cookies, never solves a verification challenge for you, and never approves a Muse request on your behalf.";

/** Honest capability declaration. Everything not true here must answer UNSUPPORTED (enforced by runConformance). */
export const CAPABILITIES = agentCapabilityManifestSchema.parse({
  vendor: "meta",
  adapterId: ADAPTER_ID,
  lane: "ui_bridge",
  guarantee: "best_effort",
  // One browser page, one Muse thread at a time. Muse keeps one continuous memory: "shared".
  context: { supported: true, resume: false, parallel: false, maxParallel: 1, isolation: "shared" },
  messaging: { send: true, stream: true, steer: false, interrupt: false, cancel: true },
  memory: { read: false, write: false, snapshot: false, opaque: true },
  tools: { tools: false, mcp: false, plugins: false, connectors: false },
  // Goals are read from the goals panel only; nothing can be created or cancelled from here.
  tasks: { list: true, schedule: false, cancel: false, background: true },
  approvals: { read: true, respond: true, exact: false },
  computer: { view: false, control: false, takeover: false },
  artifacts: { read: false, write: false, export: false },
  events: { native: false, polling: true, transcriptDerived: true, replay: true },
  // Muse runs on Meta's cloud VM; our bridge needs a local browser session.
  runtime: { alwaysOn: true, localRequired: true, cloud: true },
});

export const PACING = {
  min_action_gap_ms: [1200, 3500] as [number, number],
  min_task_gap_s: 8,
  max_tasks_per_hour: 30,
  max_tasks_per_day: 150,
};

export const META_MUSE_MANIFEST: AdapterManifest = adapterManifestSchema.parse({
  adapter_id: ADAPTER_ID,
  adapter_version: "0.1.0",
  provider: "meta",
  interface: "ui_bridge_web",
  origins: [...ENTRY_ORIGINS], // UNVERIFIED
  auth: { login_url: ENTRY_URL, logged_in_probe: "logged_in_probe", session_cookies: [] }, // cookie names unknown: none claimed
  plans: [{ plan_id: "free", label: "Free", notes: "Plans reported second-hand (Free, Power, Maximum); a card may be needed even for Free. Not verified." }, { plan_id: "power", label: "Power" }, { plan_id: "maximum", label: "Maximum" }],
  capabilities: [
    { id: "chat.create", min_capability_version: 1, plans: ["free", "power", "maximum"], pool_id: "muse-msgs", detachable: false, export_formats: [], status: "beta" },
    { id: "chat.continue", min_capability_version: 1, plans: ["free", "power", "maximum"], pool_id: "muse-msgs", detachable: false, export_formats: [], status: "beta" },
  ],
  pacing: PACING,
  selectors_version: SELECTORS_VERSION,
  agent: {
    capabilities: CAPABILITIES,
    authDescriptors: [
      {
        id: "meta-muse-browser-session",
        label: "Your Meta account (browser session)",
        authType: "browser_session",
        lane: "ui_bridge",
        guarantee: "best_effort",
        recommended: true,
        loginUrl: ENTRY_URL,
        loggedInProbe: "logged_in_probe",
        sessionCookieHints: [],
        scopes: ["chat.send", "chat.read", "approvals.read", "tasks.read", "activity.read"],
        permissionDescription: [
          "You sign in to Muse yourself in a dedicated Chrome profile on this machine. Allternit never asks for or stores your password or cookies.",
          "Allternit can type messages, read replies, the Activity log and goals, and see Muse's approval requests.",
          "Approvals are only ever answered by you. Anything Muse hands back to you (passwords, payments, verification) is yours to do in Muse.",
          "Muse is currently available in the US only (reported by press, not verified).",
        ],
        termsWarning: TERMS_WARNING,
        requiresUserOwnedSubscription: true,
      },
    ],
  },
});
