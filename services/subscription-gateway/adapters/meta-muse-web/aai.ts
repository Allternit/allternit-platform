// AAI registration for the subscription gateway's AaiHost (loaded at boot by registerVendorAdapters). OFFLINE ONLY: not
// checked live. The browser driver is lazy: nothing opens Chrome or touches Muse until the user has consented
// (SUBS_GATEWAY_MUSE_CONSENT=1). The profile is SUBS_GATEWAY_MUSE_PROFILE_DIR when set, else the profile the gateway
// resolves for provider "meta". Without either, every call answers LANE_BLOCKED / VENDOR_UNAVAILABLE, and the gateway stays usable.
// Live window: after #3617 merges, register the driver's CDP session here with registerWindowSource(WINDOW_SOURCE_KEY, ...).
import { metaMuse, PACING } from "./index.js";

export interface MuseVendorContext {
  subscriptionProfile?: (provider: string) => Promise<{ dir: string; account_id: string } | null>;
}

export function createAaiRegistration(env: NodeJS.ProcessEnv, ctx: MuseVendorContext = {}) {
  return {
    provider: metaMuse.create({
      profileDir: env.SUBS_GATEWAY_MUSE_PROFILE_DIR || undefined,
      resolveProfileDir: ctx.subscriptionProfile ? async () => (await ctx.subscriptionProfile!("meta"))?.dir : undefined,
      userConsented: env.SUBS_GATEWAY_MUSE_CONSENT === "1",
    }),
    pacing: { minGapMs: PACING.min_task_gap_s * 1000, maxPerHour: PACING.max_tasks_per_hour },
  };
}
