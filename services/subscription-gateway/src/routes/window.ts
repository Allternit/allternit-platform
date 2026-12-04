// Live window routes (vendor bot cards, contract 4c). One window per browser
// lane (an account's resident Chrome) or per registered desktop-app source (the
// Grok Bot renderer, adapters/grok-bot/cdp-driver.ts).
//
//   POST /v1/accounts/:id/window/start    → { available }
//   GET  /v1/accounts/:id/window/frame?after=<rev>&wait=<ms>   → frame | 204
//   POST /v1/accounts/:id/window/input    { rev, interacting: true, events: [...] } → { accepted, rejected, rev }
//   POST /v1/accounts/:id/window/stop
//
// First party only (scope accounts:manage, the same token the app's own relay
// holds). Frames are never stored or logged. Input refuses a password field or
// a verification challenge with 409 sign_in_elsewhere.
import { Router, type Request, type Response } from "express";
import { requireScope, type GatewayDeps } from "../http/server.js";
import { getAccount } from "../store/queries.js";
import { ScreencastSession, windowSources, type CdpLike, type CdpSource } from "../../adapters/_shared/screencast.js";
import { applyWindowInput, parseEvents, RateWindow, windowHint, type WindowHint } from "../../adapters/_shared/window-input.js";

interface Live {
  source: CdpSource;
  cdp: CdpLike | null;
  session: ScreencastSession | null;
  rate: RateWindow;
  hint?: { at: number; value: WindowHint };
}
const HINT_TTL_MS = 1000;
const live = new Map<string, Live>();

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

export function windowRouter(deps: GatewayDeps): Router {
  const router = Router();

  // account id (a browser lane) or a registered source key
  const sourceOf = (id: string): CdpSource | null => {
    const extra = windowSources.get(id);
    if (extra) return extra;
    const account = getAccount(deps.db, id);
    if (!account || !deps.pool) return null;
    const runtime = deps.pool.runtimeFor({ provider: account.provider, account_id: account.account_id });
    return runtime?.cdp ?? null;
  };

  const resolve = (req: Request, res: Response): { id: string; source: CdpSource } | null => {
    const id = req.params.id;
    const source = sourceOf(id);
    if (!source) {
      res.status(404).json({ error: "window_unavailable" });
      return null;
    }
    return { id, source };
  };

  router.post("/v1/accounts/:id/window/start", requireScope("accounts:manage"), async (req, res) => {
    const r = resolve(req, res);
    if (!r) return;
    try {
      await sessionFor(r.id, r.source);
      res.json({ available: true });
    } catch {
      res.status(502).json({ error: "window_unavailable" });
    }
  });

  router.get("/v1/accounts/:id/window/frame", requireScope("accounts:manage"), async (req, res) => {
    const r = resolve(req, res);
    if (!r) return;
    const after = Number(req.query.after ?? 0);
    const wait = Number(req.query.wait ?? 0);
    if (!Number.isFinite(after) || !Number.isFinite(wait)) {
      res.status(400).json({ error: "bad_request" });
      return;
    }
    try {
      const { s, cdp } = await sessionFor(r.id, r.source);
      const frame = await s.read(after, wait);
      res.set("Cache-Control", "no-store");
      if (!frame) {
        res.status(204).end();
        return;
      }
      // At most one hint probe per second, however fast frames arrive.
      const l = live.get(r.id);
      let hint = l?.hint;
      if (!hint || Date.now() - hint.at >= HINT_TTL_MS) {
        hint = { at: Date.now(), value: await windowHint(cdp) };
        if (l) l.hint = hint;
      }
      res.json({
        rev: frame.rev, mime: frame.mime, data: frame.data, width: frame.width, height: frame.height, at: frame.at, input: frame.input,
        focus: hint.value.focus, challenge: hint.value.challenge,
      });
    } catch {
      res.status(502).json({ error: "window_unavailable" });
    }
  });

  router.post("/v1/accounts/:id/window/input", requireScope("accounts:manage"), async (req: Request, res: Response) => {
    const r = resolve(req, res);
    if (!r) return;
    const body = (req.body ?? {}) as Record<string, unknown>;
    const events = Object.keys(body).every((k) => ["rev", "interacting", "events"].includes(k)) ? parseEvents(body.events) : null;
    if (!events || typeof body.rev !== "number") {
      res.status(400).json({ error: "bad_request" });
      return;
    }
    const existing = live.get(r.id);
    // Rule 2: only while the person is looking (a frame read under 5 s ago).
    if (body.interacting !== true || !existing?.session || !existing.session.watched) {
      res.status(409).json({ error: "not_interacting" });
      return;
    }
    try {
      const { s, cdp, rate } = await sessionFor(r.id, r.source);
      s.touch();
      const out = await applyWindowInput(cdp, events, rate);
      const rev = s.currentRev;
      if (out.error === "rate_limited") res.status(429).json({ error: "rate_limited" });
      else if (out.error === "sign_in_elsewhere")
        res.status(409).json({ error: "sign_in_elsewhere", connect: { action: { kind: "sign_in" } }, accepted: out.accepted, rejected: out.rejected, rev });
      else res.json({ accepted: out.accepted, rejected: out.rejected, rev });
    } catch {
      res.status(502).json({ error: "window_unavailable" });
    }
  });

  router.post("/v1/accounts/:id/window/stop", requireScope("accounts:manage"), async (req, res) => {
    await drop(req.params.id);
    res.json({ ok: true });
  });

  return router;
}
