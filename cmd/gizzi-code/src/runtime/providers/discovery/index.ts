/**
 * Provider Discovery
 *
 * Auto-discovers LLM providers available on the local machine without
 * requiring any user configuration. Runs at startup and injects results
 * into the provider state alongside API-key providers from models.dev.
 *
 * Three discovery channels:
 *   1. subprocess — CLI tools in PATH already authenticated (claude, llm, ollama, …)
 *   2. local      — HTTP servers on known local ports (Ollama, LM Studio, Jan, vLLM, …)
 *   3. subscription — providers that surface via a CLI but are subscription-authed
 *
 * Extension:
 *   Any service (Allternit platform, enterprise gateway, plugin) can register its own
 *   discovery hook via `Discovery.register()` before the state initializes.
 *   The hook returns zero or more DiscoveredProvider entries which are merged
 *   into the provider map under the same rules as built-in providers.
 */

import { discoverSubprocessProviders } from "./subprocess"
import { discoverLocalProviders } from "./local"
import { discoverAllternitCloud } from "./allternit-cloud"
import { discoverAllternitDevices } from "./allternit-devices"
import { discoverSubscriptionFabric } from "../fabric/discovery"
import { discoverPersonPlans } from "../person-plan/discovery"

export { getCachedAllternitPlan, refreshAllternitPlan } from "./allternit-cloud"
export { livePickerSnapshot, pickerCatalog, resetPickerCatalog, cloudBrainAccess } from "./picker-catalog"
export { ALLTERNIT_DEVICES_PROVIDER_ID, scanAllternitDevices } from "./allternit-devices"

export interface DiscoveredProvider {
  /** Unique provider ID — shown in /model list */
  id: string
  name: string
  auth_type: "api_key" | "none" | "bearer" | "subprocess"
  /** Set for subprocess providers */
  subprocess_cmd?: string
  /** Set for local/bearer providers */
  base_url?: string
  /** Set for bearer providers */
  token?: string
  /** Source label shown in /model list */
  source: "subprocess" | "local" | "subscription" | "plugin" | "platform"
  /** Provider options merged into the provider (e.g. `runtime: "fabric"`) */
  options?: Record<string, unknown>
  models: DiscoveredModel[]
  /** Subprocess CLIs: the CLI's sign-in check passed (unset = not checked). */
  signedIn?: boolean
  /** Catalog `defaultRank`: lower = preferred as the automatic default brain; unset = never automatic. */
  defaultRank?: number
}

export interface DiscoveredModel {
  id: string
  name: string
  context?: number
  /** `context` is a stand-in for the runtime's own budgeting: the source reported none. Never show it to a person. */
  contextAssumed?: true
  output?: number
  /** The provider's default model (catalog `default: true`; at most one per provider). */
  default?: boolean
  /** Position in the vendor's order, 0 = first (best/newest). */
  rank?: number
  /** A retired alias: still resolves for saved choices, never offered in a picker. */
  hidden?: boolean
  /** Allternit Cloud only: the live picker catalog says this model is not usable now; the picker greys it with `reason` and offers `action` (sign_in, add_credits). */
  locked?: { reason: string; action?: string }
}

/** Extension hook type — any module can register a discovery hook */
export type DiscoveryHook = () => Promise<DiscoveredProvider[]>

// Registry of extension hooks — populated before first state() call
const _hooks: DiscoveryHook[] = []
let _last: DiscoveredProvider[] = []
let _running: Promise<DiscoveredProvider[]> | null = null
let _attempted = false

export const Discovery = {
  last(): DiscoveredProvider[] {
    return _last
  },

  prefetch(): void {
    if (_running || _attempted) return
    void this.run()
  },
  /**
   * Register an external discovery hook.
   * Called by Allternit platform, enterprise plugins, or custom integrations.
   *
   * Example (Allternit platform plugin):
   *   Discovery.register(async () => [{
   *     id: "ai-allternit",
   *     name: "Allternit Platform LLM",
   *     auth_type: "bearer",
   *     base_url: "https://api.allternit.io/v1",
   *     token: await Allternit.getToken(),
   *     source: "platform",
   *     models: [{ id: "allternit-sonnet", name: "Allternit Sonnet" }],
   *   }])
   */
  register(hook: DiscoveryHook): void {
    _hooks.push(hook)
  },

  /**
   * Run all discovery channels and return every discovered provider.
   * Results are deduplicated by provider ID — first discovery wins.
   */
  async run(): Promise<DiscoveredProvider[]> {
    if (_running) return _running
    _attempted = true
    _running = (async () => {
      const results = await Promise.allSettled([
        discoverAllternitCloud(),
        discoverAllternitDevices(),
        discoverSubprocessProviders(),
        discoverLocalProviders(),
        discoverSubscriptionFabric(),
        // Plans the person connected (chatgpt/…, plan/…, copilot-plan/…): person-sent chat only.
        discoverPersonPlans(),
        ..._hooks.map((h) => h()),
      ])

      const seen = new Set<string>()
      const providers: DiscoveredProvider[] = []

      for (const r of results) {
        if (r.status === "rejected") continue
        for (const p of r.value) {
          if (seen.has(p.id)) continue
          seen.add(p.id)
          providers.push(p)
        }
      }

      // Ollama shows up twice: the HTTP server ("ollama") and the CLI
      // ("ollama-cli"). Desktop knows only "ollama", so the CLI copy goes
      // whenever the server reported models.
      const httpOllama = providers.some((p) => p.id === "ollama" && p.models.length > 0)
      const result = httpOllama ? providers.filter((p) => p.id !== "ollama-cli") : providers

      _last = result
      return result
    })()
    try {
      return await _running
    } finally {
      _running = null
    }
  },
}
