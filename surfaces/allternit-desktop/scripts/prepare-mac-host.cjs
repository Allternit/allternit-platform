/**
 * Builds the native Mac host (login item "Allternit", its App Intents and the
 * "Allternit Today" widget) with native/mac-host/build.sh, so the afterPack
 * hook (scripts/embed-mac-host.cjs) can put it in the app bundle at
 * Contents/Library/LoginItems/Allternit.app. Without this step the hook skips
 * embedding and Desktop ships with no Mac device access.
 *
 * macOS only; a no-op elsewhere. ALLTERNIT_SKIP_MAC_HOST=1 skips it (the
 * afterPack hook then skips embedding too).
 *
 * Idempotent: does nothing when the build is newer than every source it is
 * made from (the host, the widget, the shared providers, the Xcode project).
 */
'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

if (process.platform !== 'darwin') {
  console.log('[mac-host] Not macOS: nothing to build.');
  process.exit(0);
}
if (process.env.ALLTERNIT_SKIP_MAC_HOST === '1') {
  console.log('[mac-host] ALLTERNIT_SKIP_MAC_HOST=1: skipped.');
  process.exit(0);
}

const native = path.resolve(__dirname, '..', 'native', 'mac-host');
const ios = path.resolve(__dirname, '..', '..', 'allternit-mobile', 'ios');
const sources = [
  path.join(ios, 'AllternitMac'),
  path.join(ios, 'AllternitMacWidget'),
  path.join(ios, 'Core', 'Native'),
  path.join(ios, 'SystemSurfaces', 'AppGroup.swift'),
  path.join(ios, 'Allternit.xcodeproj', 'project.pbxproj'),
  path.join(native, 'build.sh'),
];
const output = path.join(native, 'build', 'Allternit Native.app', 'Contents', 'Info.plist');

function newestMtime(target) {
  const stat = fs.statSync(target);
  if (!stat.isDirectory()) return stat.mtimeMs;
  let newest = stat.mtimeMs;
  for (const entry of fs.readdirSync(target)) newest = Math.max(newest, newestMtime(path.join(target, entry)));
  return newest;
}

if (fs.existsSync(output)) {
  const built = fs.statSync(output).mtimeMs;
  if (sources.every((s) => !fs.existsSync(s) || newestMtime(s) <= built)) {
    console.log('[mac-host] Up to date.');
    process.exit(0);
  }
}

const result = spawnSync('bash', [path.join(native, 'build.sh')], { stdio: 'inherit' });
process.exit(result.status == null ? 1 : result.status);
