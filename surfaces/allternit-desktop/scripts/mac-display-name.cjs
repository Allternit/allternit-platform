#!/usr/bin/env node
/**
 * Makes macOS show the Desktop app as "Allternit" (privacy prompts, Privacy &
 * Security panes, Finder, Dock) WITHOUT renaming anything on disk.
 *
 * The app stays at "Allternit Desktop.app" and keeps its bundle id, CFBundleName
 * and update path, so installers, auto-update and every script that names
 * "Allternit Desktop.app" keep working. macOS takes the shown name from the
 * localized CFBundleDisplayName when Info.plist has LSHasLocalizedDisplayName
 * (set in package.json extendInfo). Proven on the native-mac spike 12-12: the
 * Calendar prompt said "Allternit" for a file named "Allternit Spike.app".
 *
 * Writes <lang>.lproj/InfoPlist.strings with CFBundleDisplayName into every
 * language folder (so the name is the same in every system language), creating
 * en.lproj if missing. Runs in afterPack, before electron-builder signs.
 *
 * CLI: node mac-display-name.cjs --app <path.app>  (re-sign the app afterwards)
 */
'use strict';

const fs = require('node:fs');
const path = require('node:path');

const DISPLAY_NAME = 'Allternit';

function applyDisplayName(app) {
  const resources = path.join(app, 'Contents', 'Resources');
  fs.mkdirSync(path.join(resources, 'en.lproj'), { recursive: true });
  const line = `"CFBundleDisplayName" = "${DISPLAY_NAME}";\n`;
  let count = 0;
  for (const entry of fs.readdirSync(resources)) {
    if (!entry.endsWith('.lproj')) continue;
    const file = path.join(resources, entry, 'InfoPlist.strings');
    let text = fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : '';
    text = text.replace(/^\s*"?CFBundleDisplayName"?\s*=.*\n?/gm, '');
    fs.writeFileSync(file, text + line, 'utf8');
    count += 1;
  }
  return count;
}

exports.applyDisplayName = applyDisplayName;

exports.default = async function macDisplayName(context) {
  if (context.electronPlatformName !== 'darwin') return;
  const app = path.join(context.appOutDir, `${context.packager.appInfo.productFilename}.app`);
  const count = applyDisplayName(app);
  console.log(`[mac-display-name] "${DISPLAY_NAME}" set in ${count} language folders.`);
};

if (require.main === module) {
  const argv = process.argv.slice(2);
  const app = argv.includes('--app') ? argv[argv.indexOf('--app') + 1] : undefined;
  if (!app) {
    console.error('usage: mac-display-name.cjs --app <path.app>');
    process.exit(2);
  }
  console.log(`[mac-display-name] "${DISPLAY_NAME}" set in ${applyDisplayName(path.resolve(app))} language folders.`);
}
