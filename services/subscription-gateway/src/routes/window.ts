// Live window routes (vendor bot cards, contract 4c). One window per browser
// lane (an account's resident Chrome) or per registered desktop-app source (the
// Grok Bot renderer, adapters/grok-bot/cdp-driver.ts).
//
//   POST /v1/accounts/:id/window/start    → { available }
//   GET  /v1/accounts/:id/window/frame?after=<rev>&wait=<ms>   → frame | 204
//   POST /v1/accounts/:id/window/input    { rev, interacting: true, events: [...] } → { accepted, rejected, rev }
//   POST /v1/accounts/:id/window/stop
//   POST /v1/accounts/:id/window/show     → { shown }  move the off-screen window onto the main display, front, for sign-in
//   POST /v1/accounts/:id/window/hide     → { hidden } put it back off screen
//
// First party only (scope accounts:manage, the same token the app's own relay
// holds). Frames are never stored or logged. Input refuses a password field or
// a verification challenge with 409 sign_in_elsewhere.
import { Router, type Request, type Response } from "express";
import { requireScope, type GatewayDeps } from "../http/server.js";
import { getAccount, getAccountBrowser, setAccountBrowser } from "../store/queries.js";
import { safariCdp, safariLane, safariSupported } from "../../adapters/_shared/safari-lane.js";
import { ScreencastSession, windowSources, type CdpLike, type CdpSource } from "../../adapters/_shared/screencast.js";
import { OFFSCREEN_POSITION } from "../worker/hidden_chrome.js";
import { applyWindowInput, challengeVisible, parseEvents, passwordFocused, RateWindow, windowHint, type WindowHint } from "../../adapters/_shared/window-input.js";

interface Live {
  source: CdpSource;
  cdp: CdpLike | null;
  session: ScreencastSession | null;
  rate: RateWindow;
  hint?: { at: number; value: WindowHint };
}
const HINT_TTL_MS = 1000;
/** Where a new Safari lane window opens, per provider (the account's own site). */
const SAFARI_START_URL: Record<string, string> = { chatgpt: "https://chatgpt.com/" };
const live = new Map<string, Live>();

/** One stable source per Safari lane: sessionFor keeps a session only while the source function is the same one. */
const safariSources = new Map<string, CdpSource>();
function safariSourceFor(id: string, url?: string): CdpSource {
  let src = safariSources.get(id);
  if (!src) {
    const cdp = safariCdp(safariLane(id, url));
    src = async () => cdp;
    safariSources.set(id, src);
  }
  return src;
}

async function sessionFor(id: string, source: CdpSource): Promise<{ s: ScreencastSession; cdp: CdpLike; rate: RateWindow }> {
  let l = live.get(id);
  if (l && l.source !== source) {
    await l.session?.stop();
    live.delete(id);
    l = undefined;
  }
  if (!l) {
    l = { source, cdp: null, session: null, rate: new RateWindow() };
    live.set(id, l);
  }
  if (!l.session || !l.cdp) {
    l.cdp = await source();
    l.session = new ScreencastSession(l.cdp);
  }
  return { s: l.session, cdp: l.cdp, rate: l.rate };
}

async function drop(id: string): Promise<void> {
  const l = live.get(id);
  live.delete(id);
  await l?.session?.stop();
  await l?.cdp?.detach?.().catch(() => {});
}

const [OFF_LEFT, OFF_TOP] = OFFSCREEN_POSITION.split(",").map(Number);

/**
 * Place the lane's own Chrome window on the main display (sign-in) or back off
 * screen. Window geometry only: no cookies, storage or profile data are read.
 * Exported for the test.
 */
export async function placeWindow(cdp: CdpLike, mode: "show" | "hide"): Promise<void> {
  const { windowId } = (await cdp.send("Browser.getWindowForTarget")) as { windowId: number };
  if (mode === "hide") {
    await cdp.send("Browser.setWindowBounds", { windowId, bounds: { windowState: "normal" } });
    await cdp.send("Browser.setWindowBounds", { windowId, bounds: { left: OFF_LEFT, top: OFF_TOP } });
    return;
  }
  let sw = 1440;
  let sh = 900;
  try {
    const r = await cdp.send("Runtime.evaluate", { expression: "[screen.availWidth, screen.availHeight]", returnByValue: true });
    const v = r?.result?.value;
    if (Array.isArray(v) && v[0] > 0 && v[1] > 0) [sw, sh] = v as number[];
  } catch {
    /* keep the default screen size */
  }
  const width = Math.max(480, Math.min(1100, sw - 80));
  const height = Math.max(400, Math.min(800, sh - 80));
  await cdp.send("Browser.setWindowBounds", { windowId, bounds: { windowState: "normal" } });
  await cdp.send("Browser.setWindowBounds", {
    windowId,
    bounds: { left: Math.round((sw - width) / 2), top: Math.round((sh - height) / 2), width, height },
  });
  await cdp.send("Page.bringToFront");
}

/** What a window op answers: the HTTP status the route sends and its JSON body (none for 204). */
export interface WindowReply {
  status: number;
  body?: Record<string, unknown>;
}

/** Last time anything read, typed or woke a lane (lane_status "last activity"). */
export const laneActivity = new Map<string, number>();
export const markLaneActivity = (id: string): void => void laneActivity.set(id, Date.now());

/**
 * The window operations behind both the routes below and the MCP lanes server
 * (src/mcp/lanes.ts), so the two can never drift: same refusals, same codes.
 */
export function windowOps(deps: GatewayDeps) {
  // account id (a browser lane) or a registered source key
  const sourceOf = (id: string): CdpSource | null => {
    const extra = windowSources.get(id);
    if (extra) return extra;
    const account = getAccount(deps.db, id);
    if (!account) return null;
    // Safari lane: one dedicated Safari window (macOS only), shared with the adapter driver through the lane registry.
    if (getAccountBrowser(deps.db, id) === "safari") {
      if (!safariSupported()) return null;
      return safariSourceFor(id, SAFARI_START_URL[account.provider]);
    }
    if (!deps.pool) return null;
    const runtime = deps.pool.runtimeFor({ provider: account.provider, account_id: account.account_id });
    return runtime?.cdp ?? null;
  };
  const notFound: WindowReply = { status: 404, body: { error: "window_unavailable" } };
  const unavailable: WindowReply = { status: 502, body: { error: "window_unavailable" } };
  // The Safari lane parks its window minimized and cannot capture it until it is shown:
  // a normal state the card answers with "Show <App> window", not a failure.
  const failed = (e: unknown): WindowReply =>
    (e as { code?: unknown } | null)?.code === "frames_unavailable"
      ? { status: 409, body: { error: "frames_unavailable", hint: "show_window" } }
      : unavailable;

  return {
    sourceOf,
    async start(id: string): Promise<WindowReply> {
      const source = sourceOf(id);
      if (!source) return notFound;
      try {
        await sessionFor(id, source);
        markLaneActivity(id);
        return { status: 200, body: { available: true } };
      } catch (e) {
        return failed(e);
      }
    },
    async frame(id: string, after: number, wait: number): Promise<WindowReply> {
      const source = sourceOf(id);
      if (!source) return notFound;
      if (!Number.isFinite(after) || !Number.isFinite(wait)) return { status: 400, body: { error: "bad_request" } };
      try {
        const { s, cdp } = await sessionFor(id, source);
        const frame = await s.read(after, wait);
        if (!frame) return { status: 204 };
        markLaneActivity(id);
        // At most one hint probe per second, however fast frames arrive.
        const l = live.get(id);
        let hint = l?.hint;
        if (!hint || Date.now() - hint.at >= HINT_TTL_MS) {
          hint = { at: Date.now(), value: await windowHint(cdp) };
          if (l) l.hint = hint;
        }
        return {
          status: 200,
          body: {
            rev: frame.rev, mime: frame.mime, data: frame.data, width: frame.width, height: frame.height, at: frame.at, input: frame.input,
            focus: hint.value.focus, challenge: hint.value.challenge,
          },
        };
      } catch (e) {
        return failed(e);
      }
    },
    async input(id: string, raw: unknown): Promise<WindowReply> {
      const source = sourceOf(id);
      if (!source) return notFound;
      const body = (raw ?? {}) as Record<string, unknown>;
      const events = Object.keys(body).every((k) => ["rev", "interacting", "events"].includes(k)) ? parseEvents(body.events) : null;
      if (!events || typeof body.rev !== "number") return { status: 400, body: { error: "bad_request" } };
      const existing = live.get(id);
      // Rule 2: only while the person is looking (a frame read under 5 s ago).
      if (body.interacting !== true || !existing?.session || existing.source !== source || !existing.session.watched) return { status: 409, body: { error: "not_interacting" } };
      try {
        const { s, cdp, rate } = await sessionFor(id, source);
        s.touch();
        const out = await applyWindowInput(cdp, events, rate);
        const rev = s.currentRev;
        markLaneActivity(id);
        if (out.error === "rate_limited") return { status: 429, body: { error: "rate_limited" } };
        if (out.error === "sign_in_elsewhere")
          return { status: 409, body: { error: "sign_in_elsewhere", connect: { action: { kind: "sign_in" } }, accepted: out.accepted, rejected: out.rejected, rev } };
        return { status: 200, body: { accepted: out.accepted, rejected: out.rejected, rev } };
      } catch {
        return unavailable;
      }
    },
    async stop(id: string): Promise<WindowReply> {
      await drop(id);
      return { status: 200, body: { ok: true } };
    },
    async place(id: string, mode: "show" | "hide"): Promise<WindowReply> {
      const source = sourceOf(id);
      if (!source) return notFound;
      try {
        const { cdp } = await sessionFor(id, source);
        await placeWindow(cdp, mode);
        return { status: 200, body: mode === "show" ? { shown: true } : { hidden: true } };
      } catch {
        return unavailable;
      }
    },
    /** Verification challenge on screen, or a password field focused (the lane's own window finishes those). */
    async signInBarrier(id: string): Promise<boolean> {
      const source = sourceOf(id);
      if (!source) return false;
      try {
        const { cdp } = await sessionFor(id, source);
        return (await challengeVisible(cdp)) || (await passwordFocused(cdp));
      } catch {
        return false;
      }
    },
  };
}

export function windowRouter(deps: GatewayDeps): Router {
  const router = Router();
  const ops = windowOps(deps);
  const send = (res: Response, r: WindowReply): void => {
    if (r.status === 204) res.status(204).end();
    else res.status(r.status).json(r.body);
  };

  router.post("/v1/accounts/:id/window/start", requireScope("accounts:manage"), async (req, res) => send(res, await ops.start(req.params.id)));

  router.get("/v1/accounts/:id/window/frame", requireScope("accounts:manage"), async (req, res) => {
    const r = await ops.frame(req.params.id, Number(req.query.after ?? 0), Number(req.query.wait ?? 0));
    if (r.status === 200 || r.status === 204) res.set("Cache-Control", "no-store");
    send(res, r);
  });

  router.post("/v1/accounts/:id/window/input", requireScope("accounts:manage"), async (req: Request, res: Response) =>
    send(res, await ops.input(req.params.id, req.body)));

  router.post("/v1/accounts/:id/window/stop", requireScope("accounts:manage"), async (req, res) => send(res, await ops.stop(req.params.id)));

  for (const mode of ["show", "hide"] as const) {
    router.post(`/v1/accounts/:id/window/${mode}`, requireScope("accounts:manage"), async (req, res) => send(res, await ops.place(req.params.id, mode)));
  }

  // Which browser holds the account's session: the lane's own Chrome profile (default) or one dedicated Safari window.
  router.post("/v1/accounts/:id/browser", requireScope("accounts:manage"), (req: Request, res: Response) => {
    const browser = (req.body as { browser?: unknown } | undefined)?.browser;
    if (browser !== "chrome" && browser !== "safari") return void res.status(400).json({ error: "bad_request" });
    if (browser === "safari" && !safariSupported()) return void res.status(409).json({ error: "safari_lane_unavailable" });
    if (!getAccount(deps.db, req.params.id)) return void res.status(404).json({ error: "account_not_found" });
    setAccountBrowser(deps.db, req.params.id, browser);
    res.json({ browser });
  });

  return router;
}
