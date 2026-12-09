const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const source = fs.readFileSync(path.join(__dirname, 'notarize.cjs'), 'utf8');
const context = { electronPlatformName: 'darwin', appOutDir: '/release/mac', packager: { appInfo: { productFilename: 'Allternit Desktop' } } };
function load(env, signature = 'Authority=Developer ID Application: Allternit\nTeamIdentifier=MQ85968PQP\n', notaryError) {
  const calls = []; const module = { exports: {} };
  vm.runInNewContext(source, { module, process: { env }, console: { log() {} }, require(name) {
    if (name === '@electron/notarize') return { notarize: async (opts) => { calls.push(opts); if (notaryError) throw notaryError; } };
    if (name === 'node:child_process') return { execFileSync() {}, spawnSync() { return { status: 0, stderr: signature }; } };
    return require(name);
  } });
  return { run: module.exports, calls };
}
const validCiEnvironment = {
  CI: 'true',
  APPLE_TEAM_ID: 'MQ85968PQP',
  APPLE_API_KEY: '/private/key.p8',
  APPLE_API_KEY_ID: 'KEYID',
  APPLE_API_ISSUER: 'ISSUER',
};
test('CI rejects missing credentials', async () => { const h = load({ CI: 'true' }); await assert.rejects(h.run(context), /Missing Apple notarization/); assert.equal(h.calls.length, 0); });
test('CI rejects incomplete API credentials', async () => { const h = load({ CI: 'true', APPLE_API_KEY: '/key.p8' }); await assert.rejects(h.run(context), /Missing Apple notarization/); });
test('CI rejects ad-hoc signatures even with valid credentials', async () => { const h = load(validCiEnvironment, 'Signature=adhoc\n'); await assert.rejects(h.run(context), /Developer ID Application/); assert.equal(h.calls.length, 0); });
test('CI rejects a different signing team', async () => { const h = load(validCiEnvironment, 'Authority=Developer ID Application: Other\nTeamIdentifier=OTHER\n'); await assert.rejects(h.run(context), /Developer ID Application/); });
test('valid CI uses API-key notarization', async () => { const h = load(validCiEnvironment); await h.run(context); assert.equal(h.calls.length, 1); assert.equal(h.calls[0].appleApiKey, validCiEnvironment.APPLE_API_KEY); assert.equal(h.calls[0].appleApiIssuer, validCiEnvironment.APPLE_API_ISSUER); assert.equal(h.calls[0].appPath, '/release/mac/Allternit Desktop.app'); });
test('notary rejection fails the build', async () => { const h = load(validCiEnvironment, undefined, new Error('Apple rejected')); await assert.rejects(h.run(context), /Apple rejected/); });
test('local keychain profiles remain supported', async () => { const h = load({ APPLE_KEYCHAIN_PROFILE: 'allternit' }); await h.run(context); assert.equal(h.calls[0].keychainProfile, 'allternit'); });
test('local unsigned and non-mac builds do not request notarization', async () => { const h = load({}); await h.run(context); const ci = load({ CI: 'true' }); await ci.run({ electronPlatformName: 'linux' }); assert.equal(h.calls.length + ci.calls.length, 0); });
