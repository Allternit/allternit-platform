// admin.allternit.com: Pages advanced-mode worker. Every request must carry a valid Cloudflare
// Access token for this application; otherwise nothing is served. Fails closed while the Access
// team domain / application AUD are unset, and guards the *.pages.dev address as well.
// Values come from ../access.json (copied in as config.js at build time); env vars override.
//
// After Access passes, the admin SPA (surfaces/admin.allternit.com/app) owns client-side routes
// such as /customers/user_123. A 404 for a GET/HEAD path with no file extension, outside /map/
// (the dependency map), is answered with the SPA's index page. Missing files still 404.
import { verifyAccessJwt } from './access.js';
import config from './config.js';

const deny = (msg) => new Response(msg, { status: 403, headers: { 'content-type': 'text/plain', 'cache-control': 'no-store', 'x-robots-tag': 'noindex' } });

export default {
  async fetch(request, env) {
    const team = env.ACCESS_TEAM_DOMAIN || config.teamDomain, aud = env.ACCESS_AUD || config.aud;
    if (!team || !aud) return deny('This admin site is locked until Cloudflare Access is configured.');
    const token = request.headers.get('cf-access-jwt-assertion');
    const who = await verifyAccessJwt(token, { team, aud }).catch(() => null);
    if (!who) return deny('Sign in through Cloudflare Access to view this page.');
    const res = await env.ASSETS.fetch(request);
    if (res.status !== 404 || !isSpaRoute(request)) return res;
    // Pages serves /index.html at "/" (it redirects /index.html to /), so ask for the root.
    return env.ASSETS.fetch(new Request(new URL('/', request.url), { method: request.method, headers: request.headers }));
  },
};

/** True for a GET/HEAD to an app route: no file extension in the last segment, not under /map/. */
export function isSpaRoute(request) {
  if (request.method !== 'GET' && request.method !== 'HEAD') return false;
  const { pathname } = new URL(request.url);
  if (pathname === '/map' || pathname.startsWith('/map/')) return false;
  const last = pathname.slice(pathname.lastIndexOf('/') + 1);
  return !last.includes('.');
}
