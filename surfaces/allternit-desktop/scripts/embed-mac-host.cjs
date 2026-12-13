#!/usr/bin/env node
/**
 * Embeds the native Mac host (native/mac-host, "Allternit Native.app") as a
 * login item inside the Desktop app (native-mac plan step 2).
 *
 *   <App>.app/Contents/Library/LoginItems/Allternit.app
 *
 * The embedded name "Allternit.app" is what Shortcuts and Spotlight show. NEVER
 * change it after the first release: macOS background items keep the old path
 * and the login item stops starting (spike 12-12, launchd exit 78; only a
 * global `sfltool resetbtm` clears it).
 *
 * As an electron-builder afterPack hook: copies the built host and signs it,
 * inside-out, before electron-builder seals the app. Skips with a log line when
 * the host build is missing or the build is not macOS.
 *
 * CLI, on an existing .app (spike / re-sign without electron-builder):
 *   node embed-mac-host.cjs --app <path.app> --identity <name|hash> [--host <Allternit Native.app>]
 * Re-signs the host, then the outer app with its own existing entitlements
 * (hardened runtime, secure timestamp).
 *
 * Env: ALLTERNIT_SKIP_MAC_HOST=1 skips; ALLTERNIT_MAC_HOST_IDENTITY / CSC_NAME pick the identity.
 */
'use strict';

const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const HOST_NAME = 'Allternit Native.app'; // build output of native/mac-host/build.sh
const EMBEDDED_NAME = 'Allternit.app'; // fixed forever once released: see header
const HOST_BUILD = path.join(__dirname, '..', 'native', 'mac-host', 'build', HOST_NAME);

function resolveIdentity(wanted) {
  const w = (wanted || '').trim();
  if (!w || w === '-') return null;
  const listing = execFileSync('security', ['find-identity', '-v', '-p', 'codesigning'], { encoding: 'utf8' });
  const ids = [...listing.matchAll(/^\s*\d+\)\s+([0-9A-F]{40})\s+"([^"]+)"/gm)].map((m) => ({ hash: m[1], name: m[2] }));
  const pick =
    ids.find((i) => i.name === w || i.hash === w) ||
    ids.find((i) => i.name === `Developer ID Application: ${w}`) ||
    ids.find((i) => i.name.endsWith(`: ${w}`));
  if (!pick) throw new Error(`[mac-host] signing identity "${w}" is not in the keychain`);
  return pick;
}

function sign(target, identity, entitlements) {
  const timestamp = identity.name.startsWith('Developer ID Application:');
  const args = ['--force', '--options', 'runtime', '--sign', identity.hash, timestamp ? '--timestamp' : '--timestamp=none'];
  if (entitlements) args.push('--entitlements', entitlements);
  args.push(target);
  execFileSync('codesign', args, { stdio: 'inherit' });
}

/** The host keeps the entitlements it was built with. */
function hostEntitlements(host, tmp) {
  const out = path.join(tmp, `${path.basename(host)}.entitlements`);
  try {
    const xml = execFileSync('codesign', ['-d', '--entitlements', ':-', host], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
    if (xml.includes('<plist')) {
      fs.writeFileSync(out, xml);
      return out;
    }
  } catch {
    /* none */
  }
  return null;
}

/** Copies the host into the app and signs the host only (the outer app is signed after). */
function embedHost(app, identity, hostSource) {
  const dest = path.join(app, 'Contents', 'Library', 'LoginItems', EMBEDDED_NAME);
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'allternit-mac-host-'));
  try {
    const ent = hostEntitlements(hostSource, tmp);
    fs.rmSync(dest, { recursive: true, force: true });
    fs.mkdirSync(path.dirname(dest), { recursive: true });
    execFileSync('ditto', [hostSource, dest]);
    // Inside-out: the "Allternit Today" widget (Contents/PlugIns/*.appex,
    // sandboxed) keeps its own entitlements and is signed before the host.
    const plugIns = path.join(dest, 'Contents', 'PlugIns');
    if (fs.existsSync(plugIns)) {
      for (const name of fs.readdirSync(plugIns).filter((n) => n.endsWith('.appex'))) {
        const appex = path.join(plugIns, name);
        sign(appex, identity, hostEntitlements(appex, tmp));
      }
    }
    sign(dest, identity, ent);
    execFileSync('codesign', ['--verify', '--strict', dest], { stdio: 'inherit' });
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
  return dest;
}

function resignApp(app, identity) {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'allternit-mac-host-'));
  try {
    const ent = path.join(tmp, 'app.entitlements');
    const xml = execFileSync('codesign', ['-d', '--entitlements', ':-', app], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
    if (xml.includes('<plist')) fs.writeFileSync(ent, xml);
    sign(app, identity, fs.existsSync(ent) ? ent : null);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

exports.default = async function embedMacHost(context) {
  if (context.electronPlatformName !== 'darwin') return;
  if (process.env.ALLTERNIT_SKIP_MAC_HOST === '1') {
    console.log('[mac-host] ALLTERNIT_SKIP_MAC_HOST=1: not embedding the native Mac host.');
    return;
  }
  if (!fs.existsSync(HOST_BUILD)) {
    console.log('[mac-host] native/mac-host/build is missing (run native/mac-host/build.sh): not embedding the native Mac host.');
    return;
  }
  const identity = resolveIdentity(
    process.env.ALLTERNIT_MAC_HOST_IDENTITY || process.env.CSC_NAME || context.packager.platformSpecificBuildOptions.identity,
  );
  if (!identity) {
    console.warn('[mac-host] Ad-hoc signed build: not embedding the native Mac host.');
    return;
  }
  const app = path.join(context.appOutDir, `${context.packager.appInfo.productFilename}.app`);
  embedHost(app, identity, HOST_BUILD);
  console.log(`[mac-host] Embedded ${EMBEDDED_NAME} in Contents/Library/LoginItems (${identity.name}).`);
};

if (require.main === module) {
  const argv = process.argv.slice(2);
  const get = (k) => (argv.includes(k) ? argv[argv.indexOf(k) + 1] : undefined);
  const app = get('--app');
  if (!app) {
    console.error('usage: embed-mac-host.cjs --app <path.app> --identity <name> [--host <Allternit Native.app>]');
    process.exit(2);
  }
  const identity = resolveIdentity(get('--identity') || process.env.ALLTERNIT_MAC_HOST_IDENTITY || process.env.CSC_NAME);
  if (!identity) throw new Error('[mac-host] --identity is required');
  const host = get('--host') || HOST_BUILD;
  if (!fs.existsSync(host)) throw new Error(`[mac-host] host build not found: ${host}`);
  embedHost(path.resolve(app), identity, host);
  resignApp(path.resolve(app), identity);
  console.log(`[mac-host] Embedded and re-signed ${app} (${identity.name}).`);
}
