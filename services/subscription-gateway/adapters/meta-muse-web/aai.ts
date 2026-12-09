// AAI registration for the subscription gateway's AaiHost (loaded at boot by registerVendorAdapters). OFFLINE ONLY: not
// checked live. The browser driver is lazy: nothing opens Chrome or touches Muse until the user has consented
// (SUBS_GATEWAY_MUSE_CONSENT=1). The profile is SUBS_GATEWAY_MUSE_PROFILE_DIR when set, else the profile the gateway
// resolves for provider "meta". Without either, every call answers LANE_BLOCKED / VENDOR_UNAVAILABLE, and the gateway stays usable.
// Live window: the driver's CDP session is registered as a window source (#3617), served at /v1/accounts/meta-muse-web/window/*.
// The source is lazy: nothing connects until a window client asks, and the driver itself refuses without consent.
import { registerWindowSource } from "../_shared/screencast.js";
import { BrowserMuseDriver, metaMuse, PACING, WINDOW_SOURCE_KEY } from "./index.js";

export interface MuseVendorContext {
  subscriptionProfile?: (provider: string) => Promise<{ dir: string; account_id: string } | null>;
}

export function createAaiRegistration(env: NodeJS.ProcessEnv, ctx: MuseVendorContext = {}) {
  const driver = new BrowserMuseDriver({
    profileDir: env.SUBS_GATEWAY_MUSE_PROFILE_DIR || undefined,
    resolveProfileDir: ctx.subscriptionProfile ? async () => (await ctx.subscriptionProfile!("meta"))?.dir : undefined,
    userConsented: env.SUBS_GATEWAY_MUSE_CONSENT === "1",
  });
  registerWindowSource(WINDOW_SOURCE_KEY, () => driver.cdpSession());
  return {
    provider: metaMuse.create({ driver }),
    pacing: { minGapMs: PACING.min_task_gap_s * 1000, maxPerHour: PACING.max_tasks_per_hour },
  };
}
