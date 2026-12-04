// Public entry: manifest + factory. Registration is aai.ts (loaded by registerVendorAdapters).
import { BrowserMuseDriver, type BrowserMuseDriverOptions } from "./browser-driver.js";
import { ADAPTER_ID, META_MUSE_MANIFEST } from "./manifest.js";
import { MetaMuseProvider, type MetaMuseProviderOptions } from "./provider.js";

export * from "./manifest.js";
export { MetaMuseProvider, MAIN_AGENT, type MetaMuseProviderOptions } from "./provider.js";
export { BrowserMuseDriver, WINDOW_SOURCE_KEY, type BrowserMuseDriverOptions, type CdpLike, type OpenPage, type PageHandle } from "./browser-driver.js";
export { ReplayMuseDriver, type ReplayOptions, type ReplayMode } from "./replay-driver.js";
export { DriverError, type MuseDriver } from "./driver.js";

export interface CreateOptions extends Partial<MetaMuseProviderOptions>, BrowserMuseDriverOptions {}
/** Factory: live browser driver unless a driver is supplied (tests/replay). Nothing launches until first use + consent. */
export function createMetaMuseProvider(opts: CreateOptions = {}): MetaMuseProvider {
  const { profileDir, resolveProfileDir, userConsented, openPage, driver, ...rest } = opts;
  return new MetaMuseProvider({ ...rest, driver: driver ?? new BrowserMuseDriver({ profileDir, resolveProfileDir, userConsented, openPage }) });
}
export const metaMuse = { adapterId: ADAPTER_ID, manifest: META_MUSE_MANIFEST, create: createMetaMuseProvider } as const;
