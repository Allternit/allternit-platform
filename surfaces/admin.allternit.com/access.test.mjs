import { test } from 'node:test';
import assert from 'node:assert/strict';
import { generateKeyPairSync, createSign } from 'node:crypto';
import { verifyAccessJwt, _clearCertCache } from './_worker.js/access.js';
import worker, { isSpaRoute } from './_worker.js/index.js';

const team = 'allternit.cloudflareaccess.com', aud = 'aud-123';
const { privateKey, publicKey } = generateKeyPairSync('rsa', { modulusLength: 2048 });
const jwk = { ...publicKey.export({ format: 'jwk' }), kid: 'k1', alg: 'RS256' };
const fetcher = async () => new Response(JSON.stringify({ keys: [jwk] }));
const b64 = (o) => Buffer.from(JSON.stringify(o)).toString('base64url');
function sign(payload, kid = 'k1', key = privateKey) {
  const head = b64({ alg: 'RS256', kid }) + '.' + b64(payload);
  return head + '.' + createSign('RSA-SHA256').update(head).sign(key).toString('base64url');
}
const good = () => ({ aud: [aud], iss: `https://${team}`, exp: Math.floor(Date.now() / 1000) + 600, email: 'owner@example.com' });

test('accepts a valid Access token', async () => {
  _clearCertCache();
  assert.equal((await verifyAccessJwt(sign(good()), { team, aud, fetcher })).email, 'owner@example.com');
});

test('rejects wrong audience, issuer, expiry, key and tampering', async () => {
  _clearCertCache();
  const other = generateKeyPairSync('rsa', { modulusLength: 2048 }).privateKey;
  const cases = [
    sign({ ...good(), aud: ['other'] }),
    sign({ ...good(), iss: 'https://evil.cloudflareaccess.com' }),
    sign({ ...good(), exp: Math.floor(Date.now() / 1000) - 5 }),
    sign(good(), 'k1', other),
    sign(good(), 'unknown-kid'),
    sign(good()).replace(/\.[^.]+\./, '.' + b64({ ...good(), email: 'x@y.z' }) + '.'),
    'not-a-jwt', '', null,
  ];
  for (const t of cases) assert.equal(await verifyAccessJwt(t, { team, aud, fetcher }), null);
});

test('worker fails closed', async () => {
  let served = 0;
  const env = (extra = {}) => ({ ASSETS: { fetch: async () => { served++; return new Response('ok'); } }, ...extra });
  const req = (h = {}) => new Request('https://admin.allternit.com/', { headers: h });
  assert.equal((await worker.fetch(req(), env())).status, 403);
  assert.equal((await worker.fetch(req(), env({ ACCESS_TEAM_DOMAIN: team, ACCESS_AUD: aud }))).status, 403);
  assert.equal((await worker.fetch(req({ 'cf-access-jwt-assertion': 'x.y.z' }), env({ ACCESS_TEAM_DOMAIN: team, ACCESS_AUD: aud }))).status, 403);
  assert.equal(served, 0);
});

// SPA fallback: only after Access passes, only for app routes, never for files or the map.
async function withAccessFetch(fn) {
  const real = globalThis.fetch;
  globalThis.fetch = async (url) => (String(url).endsWith('/cdn-cgi/access/certs') ? fetcher() : real(url));
  try { return await fn(); } finally { globalThis.fetch = real; }
}
function assetsFrom(files) {
  const asked = [];
  return {
    asked,
    fetch: async (req) => {
      const path = new URL(req.url).pathname;
      asked.push(path);
      return path in files ? new Response(files[path], { status: 200 }) : new Response('not found', { status: 404 });
    },
  };
}

test('SPA fallback serves the app for client routes after Access passes', async () => {
  _clearCertCache();
  await withAccessFetch(async () => {
    const ASSETS = assetsFrom({ '/': 'spa-index', '/assets/app.js': 'js', '/map/': 'map-index' });
    const env = { ASSETS, ACCESS_TEAM_DOMAIN: team, ACCESS_AUD: aud };
    const get = (path, init = {}) =>
      worker.fetch(new Request('https://admin.allternit.com' + path, { ...init, headers: { 'cf-access-jwt-assertion': sign(good()) } }), env);

    const route = await get('/customers/user_123');
    assert.equal(route.status, 200);
    assert.equal(await route.text(), 'spa-index');

    const asset = await get('/assets/app.js');
    assert.equal(await asset.text(), 'js');

    assert.equal((await get('/assets/missing.js')).status, 404);
    assert.equal((await get('/map/nope')).status, 404);
    assert.equal((await get('/map/')).status, 200);
    assert.equal((await get('/customers', { method: 'POST' })).status, 404);
  });
});

test('SPA fallback never serves the app without Access', async () => {
  _clearCertCache();
  const ASSETS = assetsFrom({ '/': 'spa-index' });
  const res = await worker.fetch(new Request('https://admin.allternit.com/customers'), { ASSETS, ACCESS_TEAM_DOMAIN: team, ACCESS_AUD: aud });
  assert.equal(res.status, 403);
  assert.deepEqual(ASSETS.asked, []);
});

test('isSpaRoute: extensionless GET/HEAD outside /map only', () => {
  const r = (path, method = 'GET') => new Request('https://admin.allternit.com' + path, { method });
  assert.equal(isSpaRoute(r('/emails')), true);
  assert.equal(isSpaRoute(r('/customers/user_2abc')), true);
  assert.equal(isSpaRoute(r('/activity', 'HEAD')), true);
  assert.equal(isSpaRoute(r('/favicon.ico')), false);
  assert.equal(isSpaRoute(r('/map')), false);
  assert.equal(isSpaRoute(r('/map/graph')), false);
  assert.equal(isSpaRoute(r('/emails', 'POST')), false);
});
