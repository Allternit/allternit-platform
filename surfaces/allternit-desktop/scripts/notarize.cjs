/** Notarize production macOS apps. CI must never skip signing/notarization. */
'use strict';
const { notarize } = require('@electron/notarize');
const { execFileSync, spawnSync } = require('node:child_process');
const path = require('node:path');

module.exports = async function notarizing(context) {
  if (context.electronPlatformName !== 'darwin') return;
  const env = process.env;
  let credentials;
  if (env.APPLE_KEYCHAIN_PROFILE) {
    credentials = { keychainProfile: env.APPLE_KEYCHAIN_PROFILE };
  } else if (env.APPLE_API_KEY && env.APPLE_API_KEY_ID && env.APPLE_API_ISSUER) {
    credentials = { appleApiKey: env.APPLE_API_KEY, appleApiKeyId: env.APPLE_API_KEY_ID, appleApiIssuer: env.APPLE_API_ISSUER };
  } else if (env.APPLE_ID && env.APPLE_ID_PASSWORD && env.APPLE_TEAM_ID) {
    credentials = { appleId: env.APPLE_ID, appleIdPassword: env.APPLE_ID_PASSWORD, teamId: env.APPLE_TEAM_ID };
  } else if (env.CI) {
    throw new Error('Missing Apple notarization credentials: refusing an unnotarized CI release');
  } else {
    console.log('[notarize] Local unsigned build: notarization not configured.');
    return;
  }

  const appPath = path.join(context.appOutDir, `${context.packager.appInfo.productFilename}.app`);
  if (env.CI) {
    execFileSync('/usr/bin/codesign', ['--verify', '--deep', '--strict', appPath], { stdio: 'pipe' });
    const signature = spawnSync('/usr/bin/codesign', ['--display', '--verbose=4', appPath], { encoding: 'utf8' });
    const team = env.APPLE_TEAM_ID;
    if (signature.status !== 0 || !signature.stderr.includes('Authority=Developer ID Application:') ||
        !team || !signature.stderr.split('\n').includes(`TeamIdentifier=${team}`)) {
      throw new Error('CI macOS release must carry the expected Developer ID Application signature');
    }
  }
  console.log(`[notarize] Notarizing ${appPath}`);
  await notarize({ appPath, ...credentials });
  console.log('[notarize] Notarization complete.');
};
