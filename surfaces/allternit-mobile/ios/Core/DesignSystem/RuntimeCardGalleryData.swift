#if DEBUG
// Generated for the DEBUG fixture preview (RuntimeCardGallery.swift). Compiled out of Release.
// html = cmd/allternit-api/assets/runtime-card.v1.html (its dev fixture hook);
// json = handoffs/runtime-views-everywhere-2026-12-03/fixtures/vendor-session.*.json and team-board.json.
enum RuntimeCardGalleryData {
    static let html = ##"""
<!DOCTYPE html>
<html lang="en" data-theme="light">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Runtime session</title>
<style>
  /* Runtime card View (MCP App, ui://allternit/runtime-card.v1.html). One file, no external fetches.
     Colors come from the runtime's catalog look tokens (look.terminal), light or dark by host theme.
     No line, border or shadow between the header and the body (CONTRACT D-k). */
  :root {
    --bg: #18181b; --fg: #e8e8ea; --mu: #8a8a92; --ac: #e8e8ea; --ac2: #e8e8ea; --fill: #3a3a41; --fillfg: #e8e8ea; --ok: #5fb57a; --err: #e85050;
    --tint: rgba(255,255,255,.07); --rule: rgba(255,255,255,.22);
    --mono: ui-monospace, "SF Mono", SFMono-Regular, Menlo, Consolas, "Liberation Mono", monospace;
    color-scheme: dark;
  }
  :root[data-theme="light"] { --tint: rgba(0,0,0,.05); --rule: rgba(0,0,0,.2); color-scheme: light; }
  * { box-sizing: border-box; }
  html, body { margin: 0; background: transparent; }
  body { font: 12px/1.55 var(--mono); color: var(--fg); }
  .card { background: var(--bg); color: var(--fg); border-radius: 10px; padding: 12px 14px 10px; display: flex; flex-direction: column; gap: 8px; min-width: 0; }
  .head { display: flex; align-items: center; justify-content: space-between; gap: 10px; min-width: 0; }
  .name { font-weight: 700; color: var(--fg); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; }
  .state { display: inline-flex; align-items: center; gap: 6px; color: var(--mu); flex: none; }
  .dot { width: 7px; height: 7px; border-radius: 50%; background: var(--mu); }
  .state.live .dot { background: var(--ok); }
  .state.starting .dot { background: var(--ac); animation: pulse 1.2s ease-in-out infinite; }
  .state.failed .dot { background: var(--err); }
  .state.failed { color: var(--err); }
  .scroll { max-height: 440px; overflow: auto; overflow-wrap: anywhere; word-break: break-word; scrollbar-width: thin; }
  .ln { white-space: pre-wrap; min-height: 1.55em; }
  .ln.art { white-space: pre; overflow-wrap: normal; word-break: normal; }
  .b { font-weight: 700; }
  .r-fg { color: var(--fg); } .r-mu { color: var(--mu); } .r-ac { color: var(--ac); } .r-ac2 { color: var(--ac2); } .r-ok { color: var(--ok); } .r-err { color: var(--err); }
  .box { border: 1px solid var(--rule); border-radius: 6px; padding: 6px 8px; margin-bottom: 8px; }
  .big { font-size: 1.5em; font-weight: 800; line-height: 1.2; margin: 2px 0 6px; letter-spacing: .02em; }
  .item { margin-top: 6px; }
  .item.user.shade { background: var(--tint); padding: 2px 6px; border-radius: 4px; }
  .item.user.bar { border-left: 2px solid var(--ac); padding-left: 8px; }
  .item.user.color .t { color: var(--ac); }
  .item.user.plain .t { color: var(--mu); }
  .item.step.boxed { border: 1px solid var(--rule); border-radius: 6px; padding: 3px 8px; }
  .item.run .gl { animation: pulse 1.2s ease-in-out infinite; }
  .note { color: var(--mu); margin-top: 8px; }
  .note.err { color: var(--err); }
  .screen { margin: 0; font: inherit; white-space: pre-wrap; overflow-wrap: anywhere; }
  .cur { display: inline-block; width: .6em; background: var(--fg); color: var(--bg); animation: blink 1.1s steps(1) infinite; }
  .inrow { display: flex; align-items: center; gap: 8px; margin-top: 4px; padding: 5px 8px; color: var(--fg); }
  .inrow.line { border-top: 1px solid var(--rule); border-bottom: 1px solid var(--rule); padding-left: 0; padding-right: 0; border-radius: 0; }
  .inrow.rule { border-top: 1px solid var(--rule); padding-left: 0; padding-right: 0; }
  .inrow.round { border: 1px solid var(--rule); border-radius: 8px; }
  .inrow.bar { border-left: 2px solid var(--ac); }
  .inrow.shade { background: var(--tint); border-radius: 4px; }
  .inrow.plain { padding-left: 0; }
  .inrow .gl { color: var(--ac); flex: none; white-space: pre; }
  .inrow.inrole-fg .gl { color: var(--fg); }
  .inrow input { flex: 1; min-width: 0; background: transparent; border: 0; outline: 0; color: var(--fg); font: inherit; padding: 0; }
  .inrow input::placeholder { color: var(--mu); opacity: 1; }
  .inrow input:disabled { cursor: not-allowed; }
  .inrow:focus-within { outline: 2px solid var(--ac); outline-offset: 2px; }
  .foot { display: flex; justify-content: space-between; gap: 12px; flex-wrap: wrap; color: var(--mu); white-space: pre-wrap; }
  .panel { padding: 4px 0 2px; }
  .panel .msg { color: var(--fg); }
  .panel a.act { display: inline-block; margin-top: 8px; color: var(--ac); text-decoration: underline; text-underline-offset: 3px; }
  .mark { width: 18px; height: 18px; border-radius: 5px; background: var(--fill); color: var(--fillfg); display: inline-flex; align-items: center; justify-content: center; font-weight: 800; font-size: 11px; flex: none; overflow: hidden; }
  .mark img { width: 100%; height: 100%; object-fit: contain; }
  .who { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .sub { color: var(--mu); font-weight: 400; }
  .card.app { font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif; font-size: 13px; border-radius: var(--rad, 12px); }
  .card.app .name { font-weight: 600; }
  .card.app .ln { white-space: pre-wrap; }
  .item.user.bubble { width: fit-content; max-width: 88%; margin-left: auto; background: var(--tint); padding: 6px 12px; border-radius: 14px; }
  .item.step.app { color: var(--mu); font-size: 12px; }
  .item.text.app { margin-top: 8px; }
  .btns { display: flex; flex-wrap: wrap; gap: 6px; align-items: center; }
  .btns .sp { flex: 1; }
  .btn { font: inherit; color: var(--fg); background: var(--tint); border: 0; border-radius: 6px; padding: 4px 10px; min-height: 28px; cursor: pointer; }
  .btn:hover:not(:disabled) { background: var(--rule); }
  .btns .btn.long { flex: 1 1 100%; max-width: 100%; text-align: left; border-radius: 12px !important; }
  .btn:disabled { opacity: .5; cursor: not-allowed; }
  .btn.primary { background: var(--fill); color: var(--fillfg); font-weight: 700; }
  .btn.primary:hover:not(:disabled) { background: var(--fill); filter: brightness(1.08); }
  .btn.danger { color: var(--err); }
  button:focus-visible, a:focus-visible, .scroll:focus-visible { outline: 2px solid var(--ac); outline-offset: 2px; }
  .msgline { color: var(--mu); min-height: 1.55em; }
  .msgline.err { color: var(--err); }
  .cmd { display: flex; align-items: center; gap: 8px; background: var(--tint); border-radius: 6px; padding: 5px 6px 5px 10px; margin-top: 8px; }
  .cmd code { flex: 1; min-width: 0; font: inherit; overflow-wrap: anywhere; color: var(--fg); }
  .panel .btns { margin-top: 10px; }
  .panel .why { color: var(--mu); margin-top: 6px; }
  .panel .pv { display: block; width: 100%; max-height: 150px; object-fit: cover; border-radius: 8px; margin-top: 8px; background: var(--tint); }
  .anchor { display: flex; align-items: center; gap: 10px; width: 100%; text-align: left; font: inherit; color: var(--fg); background: var(--bg); border: 0; border-radius: 10px; padding: 8px 12px; cursor: pointer; min-width: 0; }
  .anchor .last { flex: 1; min-width: 0; color: var(--mu); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .anchor .nm { font-weight: 700; flex: none; }
  .anchor:hover { filter: brightness(1.06); }
  .sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }

  /* ---- vendor bot cards: states, approvals, tasks, handoff, live window, avatar, task chip ---- */
  :root { --warn: #e0a43c; }
  :root[data-theme="light"] { --warn: #9a6700; }
  .head { flex-wrap: wrap; }
  .who { flex: 1 1 auto; }
  .card.app .sub { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; flex: 0 1 auto; }
  .vcap, .state { white-space: nowrap; }
  .hright { display: flex; align-items: center; gap: 8px; flex: none; margin-left: auto; }
  .vcap { font: inherit; font-size: 11px; color: var(--mu); background: var(--tint); border: 0; border-radius: 999px; padding: 2px 10px; min-height: 22px; cursor: pointer; display: inline-flex; align-items: center; gap: 5px; flex: none; }
  .vcap:hover { background: var(--rule); }
  .state.connecting .dot { background: var(--ac); animation: pulse 1.2s ease-in-out infinite; }
  .state.needs_approval .dot, .state.paused .dot { background: var(--warn); }
  .state.blocked .dot { background: var(--err); }
  .state.needs_approval, .state.paused { color: var(--fg); }
  .state.blocked { color: var(--err); }
  .mk { position: relative; display: inline-flex; flex: none; }
  .mk .mark.av { width: 26px; height: 26px; border-radius: 50%; background: var(--tint); }
  .mbadge { position: absolute; right: -4px; bottom: -4px; width: 13px; height: 13px; border-radius: 4px; background: var(--bg); box-shadow: 0 0 0 2px var(--bg); overflow: hidden; display: flex; align-items: center; justify-content: center; font-size: 8px; font-weight: 800; color: var(--fg); }
  .mbadge img { width: 100%; height: 100%; object-fit: contain; }
  .tchip { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; min-width: 0; font-size: 11px; color: var(--mu); }
  .tchip .pill { display: inline-flex; align-items: center; gap: 5px; background: var(--tint); border-radius: 999px; padding: 2px 10px; min-width: 0; max-width: 100%; }
  .tchip .pill .tt { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; color: var(--fg); }
  .tchip .pill.bad { color: var(--err); }
  .sbox { background: var(--tint); border-radius: 10px; padding: 8px 10px; }
  .sbox .ttl { font-weight: 600; color: var(--fg); }
  .sbox .txt { color: var(--mu); margin-top: 2px; }
  .sbox .btns { margin-top: 8px; }
  .sbox.bad .ttl { color: var(--err); }
  .aprv { background: var(--tint); border-radius: 10px; padding: 8px 10px; margin-top: 8px; }
  .aprv .ttl { font-weight: 600; color: var(--fg); }
  .aprv .what { color: var(--fg); margin-top: 2px; }
  .aprv .detail { color: var(--mu); margin-top: 2px; }
  .aprv .btns { margin-top: 8px; }
  .aprv .chosen { color: var(--mu); margin-top: 6px; }
  .trow { display: flex; align-items: baseline; gap: 8px; margin-top: 6px; min-width: 0; }
  .trow .tag { flex: none; color: var(--mu); font-size: 11px; background: var(--tint); border-radius: 999px; padding: 1px 9px; white-space: nowrap; }
  .trow.progress .tag { color: var(--ac); }
  .trow.done .tag { color: var(--ok); }
  .trow.needs_attention .tag { color: var(--warn); }
  .trow .tt { flex: 1; min-width: 0; }
  .trow .when { color: var(--mu); flex: none; font-size: 11px; }
  .hlink { display: flex; flex-wrap: wrap; align-items: center; gap: 4px 10px; margin-top: 8px; padding: 6px 10px; border-radius: 10px; background: var(--tint); }
  .hlink .rt { color: var(--fg); flex: 1 1 200px; min-width: 0; }
  .hlink .rc { color: var(--mu); font-size: 11px; }
  .hlink .rc .on { color: var(--ok); font-weight: 600; }
  .hlink .rc .bad { color: var(--err); font-weight: 600; }
  .hlink .held { flex: 1 1 100%; color: var(--warn); font-size: 11px; }
  .hlink .lk { font: inherit; color: var(--ac); background: none; border: 0; padding: 0; cursor: pointer; text-decoration: underline; text-underline-offset: 3px; }
  .notice { margin-top: 6px; color: var(--mu); }
  .notice.warn { color: var(--warn); }
  .notice.error { color: var(--err); }
  .allows { background: var(--tint); border-radius: 10px; padding: 8px 10px; margin-top: 10px; }
  .allows:focus-visible { outline: 2px solid var(--ac); outline-offset: 2px; }
  .allows .ttl { font-weight: 600; color: var(--fg); }
  .allows .sub2 { color: var(--mu); font-size: 11px; margin-top: 2px; }
  .arow { display: flex; align-items: center; gap: 4px 10px; flex-wrap: wrap; margin-top: 8px; min-width: 0; }
  .arow .aw { flex: 1 1 160px; min-width: 0; overflow-wrap: anywhere; color: var(--fg); }
  .arow .aw .au { display: block; color: var(--mu); font-size: 11px; }
  .aprv .anote { color: var(--mu); margin-top: 4px; }
  .notice .lk2 { font: inherit; color: var(--ac); background: none; border: 0; padding: 0; margin-left: 8px; cursor: pointer; text-decoration: underline; text-underline-offset: 3px; }
  .rc-src { color: var(--mu); font-size: 10.5px; background: var(--tint); border-radius: 999px; padding: 0 7px; margin-left: 8px; white-space: nowrap; }
  .scroll.live { max-height: none; }
  .livewin { position: relative; border-radius: 10px; overflow: hidden; background: var(--tint); touch-action: none; width: 100%; }
  .livewin.inp { cursor: crosshair; }
  .livewin:focus-visible { outline: 2px solid var(--ac); outline-offset: 2px; }
  .livewin img { width: 100%; height: 100%; object-fit: fill; display: block; user-select: none; -webkit-user-drag: none; }
  .livewin.min { display: flex; align-items: center; justify-content: center; min-height: 140px; padding: 16px; touch-action: auto; }
  .livewin .minwin { text-align: center; max-width: 320px; }
  .livewin .minwin .btns { justify-content: center; }
  .livewin .none { min-height: 140px; height: 100%; display: flex; align-items: center; justify-content: center; color: var(--mu); padding: 12px; text-align: center; }
  .livetag { position: absolute; left: 8px; top: 8px; display: inline-flex; align-items: center; gap: 5px; background: rgba(0,0,0,.62); color: #fff; border-radius: 999px; padding: 2px 9px; font-size: 11px; pointer-events: none; }
  .livetag i { width: 6px; height: 6px; border-radius: 50%; background: #ef4444; display: inline-block; animation: pulse 1.2s ease-in-out infinite; }
  .livehint { color: var(--mu); font-size: 11px; margin-top: 6px; }
  .livehint.err { color: var(--err); }
  .via { color: var(--mu); font-size: 11px; }
  @keyframes pulse { 0%, 100% { opacity: 1; } 50% { opacity: .35; } }
  @keyframes blink { 0%, 50% { opacity: 1; } 51%, 100% { opacity: 0; } }
  @media (prefers-reduced-motion: reduce) { .state.starting .dot, .item.run .gl, .cur { animation: none; } .btn, .anchor { transition: none; } }
  :root[data-reduced-motion="1"] .state.starting .dot, :root[data-reduced-motion="1"] .item.run .gl, :root[data-reduced-motion="1"] .cur { animation: none; }
</style>
</head>
<body>
<div id="root"></div>
<script>
(function () {
  "use strict";

  /* Tool names (CONTRACT D). The events tool is app-only. */
  var TOOLS = { events: "runtime_session_events", send: "send_to_runtime_session", stop: "stop_runtime_session",
                look: "runtime_session_set_look", terminal: "runtime_session_terminal",
                respond: "runtime_session_respond", connect: "runtime_session_connect", window: "runtime_session_window",
                windowInput: "runtime_session_window_input", chain: "runtime_session_chain",
                allows: "runtime_session_allows", allowRevoke: "runtime_session_allow_revoke" };
  var POLL_WAIT_MS = 25000;

  var root = document.getElementById("root");
  var nextId = 1, pending = {};
  var S = { session: null, runtime: null, items: [], screen: null, seq: 0, state: "starting", driver: "headless",
            local: [], pinned: true, polling: false, dead: false, dev: false, themeFromHost: false,
            msg: "", msgErr: false, busy: {}, full: false, anchorSeq: null, expanded: false,
            view: null, win: null, winRefused: null, winErr: false, devInput: false, allows: [], allowsAsked: false };

  function send(msg) { window.parent.postMessage(msg, "*"); }
  function request(method, params) {
    var id = nextId++;
    return new Promise(function (resolve, reject) {
      pending[id] = { resolve: resolve, reject: reject };
      send({ jsonrpc: "2.0", id: id, method: method, params: params });
    });
  }
  function notify(method, params) { send({ jsonrpc: "2.0", method: method, params: params || {} }); }
  function callTool(name, args) {
    return request("tools/call", { name: name, arguments: args }).then(function (r) {
      if (r && r.isError) {
        var er = new Error("tool error"), sc = r.structuredContent, tx = r.content && r.content[0] && r.content[0].text;
        er.detail = (sc && (sc.error || sc.code)) || tx || "";
        throw er;
      }
      return (r && r.structuredContent) || null;
    });
  }

  /* Code terminal link for ui/open-link (step 15 wires the footer button: it calls runtime_session_terminal,
     then request("ui/open-link", { url: terminalLink(terminalId) })). ?title= names the tab on iOS (#3595);
     web and Android ignore it. ?rs= is the runtime session id (CONTRACT C). */
  function terminalLink(terminalId) {
    var name = (S.runtime && S.runtime.name) || (S.session && S.session.name) || "Runtime";
    return "allternit://code/terminal/" + encodeURIComponent(terminalId) +
      "?rs=" + encodeURIComponent((S.session && S.session.id) || "") + "&title=" + encodeURIComponent(name);
  }

  /* ---- dev-only fixture hook ----
     A scratch harness may set window.__RUNTIME_CARD_FIXTURE__ = { session, runtime, events } and open
     this file as file:// or localhost with ?fixture=1 (optional &theme=dark|light). It is ignored on every
     other origin, so a host that serves this resource never reaches it. */
  function devFixture() {
    var loc = window.location;
    var local = loc.protocol === "file:" || loc.hostname === "localhost" || loc.hostname === "127.0.0.1";
    if (!local || !/[?&]fixture=/.test(loc.search)) return null;
    return window.__RUNTIME_CARD_FIXTURE__ || null;
  }

  /* ---- tokens ---- */
  /* fill = the neutral fill a filled control (primary button, mark) uses when the runtime has no accent token. */
  var LIGHT_BASE = { bg: "#fbfbfa", fg: "#1d1d1b", mu: "#74746f", ok: "#1a7f37", err: "#cf222e", fill: "#dcdce0" };
  var DARK_BASE = { bg: "#18181b", fg: "#e8e8ea", mu: "#8a8a92", ok: "#5fb57a", err: "#e85050", fill: "#3a3a41" };
  /* the look being drawn: session.look when the runtime has tokens for it, else terminal, else desktop */
  function lookKey() {
    var look = (S.runtime && S.runtime.look) || {};
    if (S.view === "cli" && look.terminal) return "terminal";
    if ((S.view === "app" || S.view === "live") && look.desktop) return "desktop";
    var want = (S.session && S.session.look) || look.default;
    if (want && look[want] && typeof look[want] === "object") return want;
    return look.terminal ? "terminal" : look.desktop ? "desktop" : "terminal";
  }
  function hasBoth() {
    var look = (S.runtime && S.runtime.look) || {};
    return !!(look.terminal && look.desktop);
  }
  function tokens() {
    var look = (S.runtime && S.runtime.look) || {};
    var t = look[lookKey()] || look.terminal || look.desktop || {};
    var light = document.documentElement.getAttribute("data-theme") === "light";
    var base = light ? LIGHT_BASE : DARK_BASE;
    var o = light ? (t.light || {}) : {};
    function pick(k, dflt) { return o[k] || t[k] || dflt; }
    var fg = pick("fg", base.fg), ac = pick("ac", null);
    /* No accent token: accents fall back to the text colour and filled controls to the
       neutral fill, never another runtime's colour. Text on a fill is whichever of
       near-black / white reads best on it (AA, 4.5:1, for every catalog accent). */
    var fill = ac || base.fill;
    return {
      bg: o.bg || (light ? base.bg : t.bg || base.bg), fg: fg, mu: pick("mu", base.mu),
      ac: ac || fg, ac2: pick("ac2", ac || fg), ok: pick("ok", base.ok), err: pick("err", base.err),
      fill: fill, fillfg: ac ? onFill(fill) : fg, t: t, rad: t.radius
    };
  }
  function lum(hex) {
    var m = /^#?([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(String(hex || "").trim());
    if (!m) return null;
    var h = m[1].length === 3 ? m[1].replace(/./g, "$&$&") : m[1];
    var c = [0, 2, 4].map(function (i) { var v = parseInt(h.substr(i, 2), 16) / 255; return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); });
    return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
  }
  function onFill(fill) {
    var L = lum(fill);
    if (L == null) return "#111111";
    return (L + 0.05) / (0.0056 + 0.05) >= 1.05 / (L + 0.05) ? "#111111" : "#ffffff";
  }
  function applyTokens() {
    var k = tokens(), s = document.documentElement.style;
    s.setProperty("--bg", k.bg); s.setProperty("--fg", k.fg); s.setProperty("--mu", k.mu);
    s.setProperty("--ac", k.ac); s.setProperty("--ac2", k.ac2); s.setProperty("--ok", k.ok); s.setProperty("--err", k.err);
    s.setProperty("--fill", k.fill); s.setProperty("--fillfg", k.fillfg);
    s.setProperty("--rad", (k.rad || 12) + "px");
    return k.t;
  }
  function slot(str) {
    var b = (S.session && S.session.banner) || {};
    return String(str == null ? "" : str).replace(/\{(version|model|plan|cwd)\}/g, function (_, k) { return b[k] || ""; });
  }
  function tmpl(str, a, r) {
    return slot(str).replace(/\{a\}/g, a == null ? "" : a).replace(/\{r\}/g, r == null ? "" : r);
  }

  /* ---- dom helpers ---- */
  function el(tag, cls, text) {
    var e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text !== undefined && text !== null) e.textContent = String(text);
    return e;
  }
  function role(r) { return r === "b" ? "b r-fg" : "r-" + (r || "fg"); }
  // one token line: [[text, role], ...]
  function tokLine(parts, a, r, cls) {
    var d = el("div", "ln" + (cls ? " " + cls : ""));
    (parts || []).forEach(function (p) {
      var sp = el("span", role(p[1]), tmpl(p[0], a, r));
      d.appendChild(sp);
    });
    return d;
  }
  function hasText(parts) { return parts.some(function (p) { return tmpl(p[0], "", "").trim() !== ""; }); }

  /* ---- render ---- */
  var STATE_LABEL = { starting: "starting", live: "live", idle: "idle", failed: "failed", connect: "not connected", connecting: "connecting", needs_approval: "needs approval", paused: "paused", blocked: "needs you" };
  /* ---- vendor bot cards (CONTRACT-vendor-bot-cards.md 4b-4d) ---- */
  /* Vendor status words come from runtime.words.status (the adapter look-profile). */
  function stLabel(st) {
    var w = (S.runtime && S.runtime.words && S.runtime.words.status) || {};
    var ses = S.session || {}, rs = ses.connect && ses.connect.reason;
    if (st === "connect") {
      if (rs === "not_signed_in" || rs === "not_connected") return w.signed_out || STATE_LABEL.connect;
      if (rs === "app_not_running") return w.consent || STATE_LABEL.connect;
      return STATE_LABEL.connect;
    }
    if (st === "paused") return (ses.pause && w[ses.pause.reason]) || w.paused || STATE_LABEL.paused;
    if (st === "blocked") return w.blocked || STATE_LABEL.blocked;
    if (st === "needs_approval") return w.needs_approval || STATE_LABEL.needs_approval;
    if (st === "live" && w.working) return w.working;
    if (st === "idle" && w.idle) return w.idle;
    return STATE_LABEL[st] || st;
  }
  var VIEW_LABEL = { app: "App look", live: "Live window", cli: "CLI" };
  function isGateway() {
    return !!(S.session && S.session.driver === "gateway") || !!(S.runtime && S.runtime.adapter && S.runtime.adapter.kind === "gateway");
  }
  function windowAvailable() {
    var ses = S.session || {}, looks = ses.looks || [];
    return looks.indexOf("window") >= 0 && !!(ses.window && ses.window.available) && S.state !== "connect";
  }
  function views() {
    var v = ["app"], look = (S.runtime && S.runtime.look) || {};
    if (windowAvailable()) v.push("live");
    if (look.terminal && look.desktop && !isGateway()) v.push("cli");
    return v;
  }
  function curView() {
    var vs = views(), v = S.view || (S.session && S.session.look === "window" ? "live" : lookKey() === "terminal" ? "cli" : "app");
    return vs.indexOf(v) >= 0 ? v : vs[0];
  }
  function actView() {
    var vs = views(), to = vs[(vs.indexOf(curView()) + 1) % vs.length];
    S.view = to; S.msg = ""; S.winRefused = null; render();
    if (S.dev || !isGateway()) return;
    callTool(TOOLS.look, { runtimeSessionId: sid(), look: to === "live" ? "window" : to === "cli" ? "terminal" : "desktop" }).then(function (d) {
      if (d && d.session) S.session = d.session;
    }).catch(function () {});
  }

  /* ---- Live window: frames only while visible, clicks and typing through runtime_session_window_input ---- */
  var WIN = { token: 0, running: false };
  function liveVisible() {
    return !S.dev && !S.dead && !document.hidden && !isOldAnchor() && S.state !== "connect" && curView() === "live";
  }
  function syncFrames() {
    var want = liveVisible();
    if (want && !WIN.running) startFrames();
    else if (!want && WIN.running) { WIN.token++; WIN.running = false; }
  }
  function startFrames() {
    var tok = ++WIN.token, fails = 0;
    WIN.running = true;
    (function loop() {
      if (tok !== WIN.token) return;
      callTool(TOOLS.window, { runtimeSessionId: sid(), after: (S.win && S.win.rev) || 0, waitMs: 15000 }).then(function (d) {
        if (tok !== WIN.token) return;
        fails = 0; S.winErr = false;
        if (d && d.unavailable === "frames_unavailable") {
          // The lane's window is parked minimized: a normal state, not an error. Look again slowly.
          if (!S.winMin) { S.winMin = true; S.win = null; render(); }
          setTimeout(loop, 2500);
          return;
        }
        var f = d && (d.frame || d), wasMin = S.winMin;
        if (f && f.data && f.rev != null) { S.winMin = false; setFrame(f); if (wasMin) render(); }
        setTimeout(loop, f && f.data ? 30 : 400);
      }).catch(function () {
        if (tok !== WIN.token) return;
        fails++; S.winErr = true; updateLiveMeta();
        if (fails > 8) { WIN.running = false; return; }
        setTimeout(loop, Math.min(10000, 800 * Math.pow(2, fails)));
      });
    })();
  }
  function setFrame(f) {
    var had = !!(S.win && S.win.src);
    S.win = { rev: f.rev, src: "data:" + (f.mime || "image/jpeg") + ";base64," + f.data, width: f.width || 1280, height: f.height || 800, at: f.at || null, input: f.input || null };
    var im = root.querySelector(".livewin img");
    if (had && im) { im.src = S.win.src; updateLiveMeta(); } else render();
  }
  function ago(iso) {
    var t = iso ? Date.parse(iso) : NaN;
    if (isNaN(t)) return "";
    var s = Math.max(0, Math.round((Date.now() - t) / 1000));
    return s < 5 ? "just now" : s < 90 ? s + "s ago" : Math.round(s / 60) + " min ago";
  }
  function appName() { return (S.runtime && S.runtime.desktopApp && S.runtime.desktopApp.name) || rtName(); }
  function doShowWindow() {
    if (S.busy.showwin) return;
    if (S.dev) return say("Dev fixture: this would call runtime_session_connect with show_window.");
    S.busy.showwin = true; say("Showing the window…");
    callTool(TOOLS.connect, { runtimeSessionId: sid(), action: "show_window" }).then(function () {
      S.busy.showwin = false; S.msg = ""; S.winMin = false; render();
    }).catch(function () { S.busy.showwin = false; say("That did not work. Try again.", true); });
  }
  function canInput() {
    var ses = S.session || {}, wi = ses.window && ses.window.input, fi = S.win && S.win.input, c = ses.connect && ses.connect.reason;
    if (!wi || !wi.supported || (fi && fi.supported === false) || !S.win) return false;
    if (S.state === "blocked" && ses.block && ses.block.reason === "lane_blocked") return false;
    if (c === "no_computer" || c === "host_offline") return false;
    return !S.winRefused;
  }
  function liveHint() {
    var ses = S.session || {}, wi = ses.window && ses.window.input, app = (S.runtime && S.runtime.desktopApp && S.runtime.desktopApp.name) || rtName();
    if (S.winRefused) return "Sign in on " + app + "'s own window on this computer. Passwords never pass through Allternit.";
    if (S.winErr) return "The window is not answering. Trying again.";
    if (!S.win) return "";
    if (!wi || !wi.supported) return "View only. Open " + app + " to type.";
    if (!canInput()) return "Input is off while " + app + " is blocked or offline.";
    return "Click the window to use it, then type. Esc leaves it." + (wi.best_effort ? " Typing is best effort here." : "");
  }
  function updateLiveMeta() {
    var h = root.querySelector(".livehint");
    if (h) { h.textContent = liveHint(); h.className = "livehint" + (S.winRefused || S.winErr ? " err" : ""); }
    var a = root.querySelector(".livetag span:last-child");
    if (a && S.win) a.textContent = "Live" + (ago(S.win.at) ? " · " + ago(S.win.at) : "");
  }
  var IQ = { ev: [], timer: null, last: 0 };
  function qInput(ev) {
    if (!canInput() || !liveVisible() && !S.dev) return;
    if (S.dev) { if (!S.devInput) { S.devInput = true; say("Dev fixture: input would call runtime_session_window_input."); } return; }
    var l = IQ.ev[IQ.ev.length - 1];
    if (ev.type === "text" && l && l.type === "text" && l.text.length + ev.text.length <= 2000) l.text += ev.text; else IQ.ev.push(ev);
    if (!IQ.timer) IQ.timer = setTimeout(flushInput, 40);
  }
  function flushInput() {
    IQ.timer = null;
    var evs = IQ.ev.splice(0, 64);
    if (IQ.ev.length) IQ.timer = setTimeout(flushInput, 40);
    if (!evs.length || !liveVisible() || !S.win) return;
    callTool(TOOLS.windowInput, { runtimeSessionId: sid(), rev: S.win.rev, interacting: true, events: evs }).catch(function (e) {
      var d = String((e && e.detail) || "");
      if (/sign_in_elsewhere/.test(d)) { S.winRefused = "sign_in_elsewhere"; IQ.ev = []; render(); }
    });
  }
  var MODS = [["shiftKey", "shift"], ["ctrlKey", "ctrl"], ["altKey", "alt"], ["metaKey", "meta"]], BTN = ["left", "middle", "right"];
  function mods(ev) { return MODS.filter(function (m) { return ev[m[0]]; }).map(function (m) { return m[1]; }); }
  function clamp01(n) { return Math.max(0, Math.min(1, n)); }
  function wireInput(wrap, im) {
    function pos(ev) { var r = im.getBoundingClientRect(); return { x: clamp01((ev.clientX - r.left) / (r.width || 1)), y: clamp01((ev.clientY - r.top) / (r.height || 1)) }; }
    function plainChar(ev) { return ev.key && ev.key.length === 1 && !ev.ctrlKey && !ev.metaKey && !ev.altKey; }
    wrap.addEventListener("pointerdown", function (ev) {
      if (!canInput()) return;
      wrap.focus({ preventScroll: true });
      try { wrap.setPointerCapture(ev.pointerId); } catch (e) {}
      var p = pos(ev);
      qInput({ type: "mouse", action: "down", x: p.x, y: p.y, button: BTN[ev.button] || "left", modifiers: mods(ev) });
      ev.preventDefault();
    });
    wrap.addEventListener("pointerup", function (ev) {
      if (!canInput()) return;
      var p = pos(ev);
      qInput({ type: "mouse", action: "up", x: p.x, y: p.y, button: BTN[ev.button] || "left", modifiers: mods(ev) });
      ev.preventDefault();
    });
    wrap.addEventListener("pointermove", function (ev) {
      if (!ev.buttons || !canInput()) return;
      var now = Date.now(); if (now - IQ.last < 50) return; IQ.last = now;
      var p = pos(ev);
      qInput({ type: "mouse", action: "move", x: p.x, y: p.y, button: BTN[ev.button] || "left", modifiers: mods(ev) });
    });
    wrap.addEventListener("wheel", function (ev) {
      if (!canInput()) return;
      var p = pos(ev);
      qInput({ type: "mouse", action: "wheel", x: p.x, y: p.y, deltaX: Math.round(ev.deltaX), deltaY: Math.round(ev.deltaY), modifiers: mods(ev) });
      ev.preventDefault();
    }, { passive: false });
    wrap.addEventListener("contextmenu", function (ev) { if (canInput()) ev.preventDefault(); });
    wrap.addEventListener("keydown", function (ev) {
      if (ev.key === "Escape") { wrap.blur(); return; }
      if (ev.key === "Tab" || !canInput()) return;
      if (plainChar(ev)) qInput({ type: "text", text: ev.key });
      else qInput({ type: "key", action: "down", key: ev.key, code: ev.code, modifiers: mods(ev) });
      ev.preventDefault();
    });
    wrap.addEventListener("keyup", function (ev) {
      if (ev.key === "Escape" || ev.key === "Tab" || !canInput() || plainChar(ev)) return;
      qInput({ type: "key", action: "up", key: ev.key, code: ev.code, modifiers: mods(ev) });
      ev.preventDefault();
    });
    wrap.addEventListener("paste", function (ev) {
      if (!canInput()) return;
      var tx = (ev.clipboardData && ev.clipboardData.getData("text")) || "";
      if (tx) qInput({ type: "text", text: tx.slice(0, 2000) });
      ev.preventDefault();
    });
  }
  function renderLive(host) {
    var w = el("div", "livewin"), im = null;
    w.id = "rc-live";
    if (S.winMin && !(S.win && S.win.src)) {
      var app = appName(), pn = el("div", "minwin");
      pn.setAttribute("role", "status");
      pn.appendChild(el("div", "msg", "The " + app + " window is minimized. Show it to see it live here."));
      var mb = el("div", "btns"); mb.style.marginTop = "10px";
      mb.appendChild(btn("Show " + app + " window", "primary", "showwindow", doShowWindow));
      if (views().indexOf("app") >= 0) mb.appendChild(btn("Use the App look", "", "applook", actView));
      pn.appendChild(mb);
      w.style.aspectRatio = "16 / 10"; w.className += " min";
      w.appendChild(pn);
      host.appendChild(w);
      return;
    }
    if (S.win && S.win.src) {
      w.style.aspectRatio = S.win.width + " / " + S.win.height;
      im = el("img"); im.alt = "Live window of " + rtName(); im.src = S.win.src; im.draggable = false;
      im.addEventListener("error", function () { if (im.parentNode) im.parentNode.removeChild(im); });
      w.appendChild(im);
      var tag = el("span", "livetag"); tag.appendChild(el("i")); tag.appendChild(el("span", null, "Live" + (ago(S.win.at) ? " · " + ago(S.win.at) : ""))); w.appendChild(tag);
    } else {
      w.style.aspectRatio = "16 / 10";
      w.appendChild(el("div", "none", S.winErr ? "The window is not answering. Trying again." : "Waiting for the first frame…"));
    }
    if (im && canInput()) {
      w.className += " inp"; w.tabIndex = 0; w.setAttribute("role", "group");
      w.setAttribute("aria-label", "Live window of " + rtName() + ". Click it, then type. Escape leaves it.");
      wireInput(w, im);
    }
    host.appendChild(w);
    var h = el("div", "livehint" + (S.winRefused || S.winErr ? " err" : ""), liveHint());
    h.setAttribute("role", "status");
    host.appendChild(h);
    if (S.winRefused) {
      var br = el("div", "btns"); br.style.marginTop = "8px";
      br.appendChild(btn("Sign in", "primary", "signin", function () { doConnect("sign_in"); }));
      br.appendChild(btn("Try again", "", "retry", function () { S.winRefused = null; render(); }));
      host.appendChild(br);
    }
  }

  /* ---- approvals, tasks, handoffs, notices (4d) ---- */
  var DEC = {};
  function wd(k, d) { var w = (S.runtime && S.runtime.words) || {}; return w[k] != null ? w[k] : d; }
  function respond(it, opt) {
    var key = it.approvalId || ("s" + it.seq);
    if (DEC[key] && DEC[key].busy) return;
    DEC[key] = { busy: true, label: opt.label };
    if (S.dev) { DEC[key] = { busy: false, label: opt.label, status: opt.kind === "deny" ? "denied" : "approved" }; return render(); }
    render();
    callTool(TOOLS.respond, { runtimeSessionId: sid(), approvalId: it.approvalId, optionId: opt.id }).then(function (d) {
      DEC[key] = { busy: false, label: opt.label, status: opt.kind === "deny" ? "denied" : "approved" };
      /* Always allow that made no rule (money, send-as-you): say so, in our words, not the vendor's. */
      if (opt.kind === "approve_always" && d && !d.allow) DEC[key].note = "This kind of action can only be allowed once.";
      if (d) ingest(d);
      if (opt.kind === "approve_always") loadAllows();
      render();
    }).catch(function () { delete DEC[key]; say("That answer did not go through. Try again.", true); });
  }
  function renderApproval(it, i) {
    var v = it.variant || "approve", W = wd("approval", {}), name = rtName(), key = it.approvalId || ("s" + (it.seq != null ? it.seq : i));
    var box = el("div", "item aprv rc-approval"), d = DEC[key];
    var title = it.title || (v === "handoff" ? (wd("handoff", {}).title || "Do this in " + name) : v === "askfirst" ? wd("askFirst", "Ask first") : (W.title || "Needs your approval"));
    box.appendChild(el("div", "ttl rc-approval-title", title));
    if (it.what) box.appendChild(el("div", "what rc-approval-what", it.what));
    if (it.detail) box.appendChild(el("div", "detail rc-approval-detail", it.detail));
    var status = (d && d.status) || it.status || "pending";
    if (status !== "pending") {
      var by = it.by === "in_app" ? " in " + name : "";
      var lab = status === "approved" ? "You approved this" : status === "denied" ? "You denied this" : status === "expired" ? "This request expired" : "This request was cancelled";
      box.appendChild(el("div", "chosen rc-approval-chosen", lab + (status === "approved" || status === "denied" ? by : "")));
      if (d && d.note) box.appendChild(el("div", "anote rc-approval-note", d.note));
      return box;
    }
    var row = el("div", "btns rc-approval-btns"), busy = !!(d && d.busy);
    if (v === "handoff" || !(it.options && it.options.length)) {
      var ac = it.action || {};
      row.appendChild(btn(ac.label || wd("handoff", {}).open || "Open " + name, "primary", "open", function () {
        openLink(ac.url || "allternit://open").catch(function () { say("Could not open " + name + ".", true); });
      }));
    } else {
      var first = true;
      it.options.forEach(function (o, n) {
        var cls = o.kind === "deny" ? "danger" : first && o.kind === "approve" ? "primary" : "";
        if (o.kind === "approve") first = false;
        var b = btn(o.label, cls, "opt" + n, function () { respond(it, o); });
        if (busy) b.disabled = true;
        if (String(o.label || "").length > 16) b.className += " long";
        row.appendChild(b);
      });
      if (busy) row.appendChild(el("span", "via", "Waiting for your confirm…"));
    }
    box.appendChild(row);
    return box;
  }
  function renderTask(it) {
    var T = wd("tasks", { progress: "In progress", scheduled: "Scheduled", done: "Completed" }), st = it.status || "progress";
    var routine = !!it.routine;
    var r = el("div", "item trow rc-" + (routine ? "routine" : "task") + " " + st + (routine ? " routine" : ""));
    var tag = routine ? wd("routine", "Routine") : (T[st] || (st === "needs_attention" ? "Needs attention" : st));
    r.appendChild(el("span", "tag rc-tag", tag));
    r.appendChild(el("span", "tt rc-task-title", it.title || ""));
    var when = routine ? it.schedule : it.when;
    if (!routine && it.progress && it.progress.length === 2) when = it.progress[0] + " of " + it.progress[1] + (when ? " · " + when : "");
    if (when) r.appendChild(el("span", "when rc-task-when", when));
    return r;
  }
  var RC_LABEL = { sent: "Sent", delivered: "Delivered", read: "Read", answered: "Answered", failed: "Failed" }, RC_ORDER = ["sent", "delivered", "read", "answered"];
  function renderHandoff(it) {
    var r = el("div", "item hlink"), name = rtName(), peer = (it.peer && it.peer.name) || "another bot";
    r.appendChild(el("span", "rt", it.direction === "in" ? peer + " → " + name : name + " → " + peer));
    var rcs = it.receipts || [], lastSt = rcs.length ? rcs[rcs.length - 1].state : "sent", rc = el("span", "rc");
    if (lastSt === "failed") rc.appendChild(el("span", "bad", "Failed"));
    else {
      var lv = Math.max(1, RC_ORDER.indexOf(lastSt) + 1);
      RC_ORDER.slice(0, 4).forEach(function (s, n) {
        if (n >= 3 && lv < 4 && n > lv) return;
        if (n) rc.appendChild(document.createTextNode(" · "));
        rc.appendChild(el("span", n < lv ? "on" : "", RC_LABEL[s] + (n < lv ? " ✓" : "")));
      });
    }
    r.appendChild(rc);
    if (it.screened && it.screened.flagged > 0) r.appendChild(el("span", "held", "Held for your review. Nothing was sent."));
    if (it.peer && it.peer.runtimeSessionId) {
      var lk = el("button", "lk", "Open " + peer + " card"); lk.type = "button"; lk.setAttribute("data-fid", "hl");
      lk.addEventListener("click", function () { openLink("allternit://runtime-card/" + encodeURIComponent(it.peer.runtimeSessionId)).catch(function () {}); });
      r.appendChild(lk);
    }
    return r;
  }
  function renderNotice(it) {
    var n = el("div", "item notice " + (it.level || "info"));
    n.appendChild(el("span", null, it.text || ""));
    if (it.action && it.action.url) {
      var lb = btn(it.action.label || "Open", "", "notice", function () { openLink(it.action.url).catch(function () {}); });
      lb.style.marginLeft = "8px"; n.appendChild(lb);
    }
    if (it.code === "standing_allow") {
      var rv = el("button", "lk2", "Revoke"); rv.type = "button"; rv.setAttribute("data-fid", "allow-jump");
      rv.addEventListener("click", jumpToAllows); n.appendChild(rv);
    }
    return n;
  }

  /* ---- standing rules: the bot's "Always allow" rules, listed and revocable (GAP 40) ---- */
  function loadAllows() {
    if (S.dev || !S.session) return Promise.resolve();
    return callTool(TOOLS.allows, { runtimeSessionId: sid() }).then(function (d) {
      S.allows = (d && Array.isArray(d.allows)) ? d.allows : []; render();
    }).catch(function () {});
  }
  function jumpToAllows() {
    var sec = root.querySelector(".allows");
    if (!sec) return;
    sec.scrollIntoView({ block: "nearest" });
    S.pinned = false; sec.focus();
  }
  function allowWords(a) {
    var tool = String(a.tool || "this tool"), target = a.target ? String(a.target) : "";
    return tool.charAt(0).toUpperCase() + tool.slice(1) + (target ? " on " + target : "");
  }
  function revokeAllow(a) {
    var key = "allow_" + a.id;
    if (S.busy[key]) return;
    if (S.dev) { S.allows = S.allows.filter(function (x) { return x.id !== a.id; }); return say("Rule revoked. " + rtName() + " will ask again."); }
    S.busy[key] = true; render();
    callTool(TOOLS.allowRevoke, { runtimeSessionId: sid(), allowId: a.id }).then(function (d) {
      S.busy[key] = false;
      S.allows = (d && Array.isArray(d.allows)) ? d.allows : S.allows.filter(function (x) { return x.id !== a.id; });
      say("Rule revoked. " + rtName() + " will ask again.");
    }).catch(function () { S.busy[key] = false; say("Could not revoke that rule. Try again.", true); loadAllows(); });
  }
  function renderAllows() {
    if (!S.allows || !S.allows.length) return null;
    var box = el("div", "allows rc-allows"); box.tabIndex = -1; box.setAttribute("role", "group");
    box.setAttribute("aria-label", "Standing rules");
    box.appendChild(el("div", "ttl", "Standing rules"));
    box.appendChild(el("div", "sub2", rtName() + " does these without asking. Money and sending as you always ask."));
    S.allows.forEach(function (a) {
      var row = el("div", "arow rc-allow"), w = el("div", "aw", allowWords(a));
      if (a.uses) w.appendChild(el("span", "au", "Used " + a.uses + (a.uses === 1 ? " time" : " times")));
      row.appendChild(w);
      var b = btn("Revoke", "danger", "revoke", function () { revokeAllow(a); }, "Revoke: " + allowWords(a));
      if (S.busy["allow_" + a.id]) b.disabled = true;
      row.appendChild(b); box.appendChild(row);
    });
    return box;
  }
  var SRC_LABEL = { lane: "lane", mcp: "MCP", channel: "channel", allternit: "Allternit" }, GUAR_LABEL = { best_effort: "best effort", inferred: "inferred" };
  function srcChip(it) {
    if (!it.final || !it.source || !it.guarantee || it.guarantee === "exact") return null;
    return el("span", "rc-src", (SRC_LABEL[it.source] || it.source) + " · " + (GUAR_LABEL[it.guarantee] || it.guarantee));
  }

  /* ---- states: connecting, paused with countdown, blocked with launch fallback ---- */
  function launchUrl() {
    var c = (S.session && S.session.connect) || {}, rt = (S.runtime && S.runtime.connect) || {};
    return platformLaunch({ launch: c.launch || rt.launch }) || platformLaunch(rt);
  }
  function appLabel() { return (S.runtime && S.runtime.desktopApp && S.runtime.desktopApp.name) || rtName(); }
  function clock(iso) {
    var t = Date.parse(iso); if (isNaN(t)) return "";
    return new Date(t).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  }
  function countdown(iso) {
    var t = Date.parse(iso); if (isNaN(t)) return "";
    var s = Math.max(0, Math.round((t - Date.now()) / 1000));
    if (s === 0) return "now";
    if (s >= 3600) return "in " + Math.floor(s / 3600) + " h " + Math.floor((s % 3600) / 60) + " min";
    return "in " + Math.floor(s / 60) + ":" + ("0" + (s % 60)).slice(-2);
  }
  function renderStatusBox() {
    var st = S.state, ses = S.session || {}, name = rtName(), box = null;
    if (st === "connecting") {
      box = el("div", "sbox rc-panel"); box.setAttribute("data-panel", "connecting");
      box.appendChild(el("div", "ttl", "Connecting to " + name + "…"));
      box.appendChild(el("div", "txt", "Signing in or picking the agent. This card updates when it is ready."));
    } else if (st === "paused") {
      var p = ses.pause || {}, W = (S.runtime && S.runtime.words && S.runtime.words.status) || {};
      box = el("div", "sbox rc-panel"); box.setAttribute("data-panel", "paused");
      box.appendChild(el("div", "ttl", W[p.reason] || W.paused || "Paused"));
      if (p.retryAt) {
        var tx = el("div", "txt"); tx.appendChild(document.createTextNode("Allternit tries again "));
        var cd = el("span", null, countdown(p.retryAt)); cd.setAttribute("data-countdown", p.retryAt); tx.appendChild(cd);
        var at = clock(p.retryAt); if (at) tx.appendChild(document.createTextNode(" (" + at + ")."));
        box.appendChild(tx);
      } else box.appendChild(el("div", "txt", "Allternit tries again on its own."));
    } else if (st === "blocked") {
      var b = ses.block || {}, a = b.action || {};
      box = el("div", "sbox bad rc-panel"); box.setAttribute("data-panel", "blocked");
      box.appendChild(el("div", "ttl", b.reason === "refused" ? "Not allowed" : b.reason === "adapter_drift" ? "Allternit can't read " + name + " right now" : "Needs you"));
      box.appendChild(el("div", "txt", b.message || "This card is blocked."));
      var row = el("div", "btns"), done = {};
      if ((a.kind === "launch" || a.kind === "open_app") && a.url) {
        row.appendChild(btn(a.label || "Open " + appLabel(), "primary", "open", function () { openLink(a.url).catch(function () { say("Could not open the link.", true); }); }));
        done[a.url] = 1;
      }
      var lu = launchUrl();
      if (lu && !done[lu]) row.appendChild(btn("Open " + appLabel(), row.children.length ? "" : "primary", "launch", function () { openLink(lu).catch(function () { say("Could not open the link.", true); }); }));
      if (b.reason === "lane_blocked" || (a.kind === "sign_in")) row.appendChild(btn("Sign in", "", "signin", function () { doConnect("sign_in"); }));
      if (row.children.length) box.appendChild(row);
    }
    return box;
  }
  var cdTimer = null;
  function syncCountdown() {
    var need = S.state === "paused" && !!root.querySelector("[data-countdown]");
    if (need && !cdTimer) cdTimer = setInterval(function () {
      var n = root.querySelector("[data-countdown]");
      if (!n) { clearInterval(cdTimer); cdTimer = null; return; }
      n.textContent = countdown(n.getAttribute("data-countdown"));
    }, 1000);
    else if (!need && cdTimer) { clearInterval(cdTimer); cdTimer = null; }
  }

  /* ---- connect and setup panel (4b connect reasons) ---- */
  function doConnect(action, agentId) {
    if (S.busy["c_" + action]) return;
    if (S.dev) return say("Dev fixture: this would call runtime_session_connect with " + action + ".");
    S.busy["c_" + action] = true; say(action === "check" ? "Checking…" : "Working…");
    callTool(TOOLS.connect, { runtimeSessionId: sid(), action: action, externalAgentId: agentId }).then(function (d) {
      S.busy["c_" + action] = false;
      if (d) ingest(d);
      S.msg = ""; render();
      if (d && d.viewerUrl) openLink(d.viewerUrl).catch(function () { say("Could not open the sign-in window.", true); });
    }).catch(function () { S.busy["c_" + action] = false; say("That did not work. Try again.", true); });
  }
  var VWHY = {
    not_connected: "Allternit uses your own account. Nothing is copied.",
    not_signed_in: "You sign in inside the lane's own window on this computer. Passwords and cookies never pass through Allternit.",
    pick_agent: "Pick the one this card talks to.",
    host_offline: "The computer that runs this lane is offline.",
    app_not_running: "Allternit has to reopen it with a debug port, which quits it first. Nothing happens until you click.",
    no_plan: "This account has no plan that includes it.",
    no_computer: "No computer is connected to this account. Runtimes run on your computer."
  };
  function renderVendorConnect(host, c) {
    var a = c.action || {}, name = rtName(), p = el("div", "panel rc-panel");
    p.setAttribute("data-panel", "connect");
    p.appendChild(el("div", "msg", c.message || "Connect " + name + " to use it here."));
    var why = VWHY[c.reason]; if (why) p.appendChild(el("div", "why", why));
    var row = el("div", "btns");
    if (a.kind === "pick_agent") {
      (c.choices || []).forEach(function (ch, i) {
        row.appendChild(btn(ch.name || ch.externalAgentId, i === 0 ? "primary" : "", "pick" + i, function () { doConnect("pick_agent", ch.externalAgentId); }));
      });
    } else if (a.kind === "sign_in") {
      row.appendChild(btn("Sign in", "primary", "signin", function () { doConnect("sign_in"); }));
      row.appendChild(btn("Check again", "", "check", function () { doConnect("check"); }));
    } else if (a.kind === "relaunch_app") {
      row.appendChild(btn("Reopen " + appLabel(), "primary", "relaunch", function () { doConnect("relaunch_app"); }));
    } else if (a.kind === "connect_account" || a.kind === "connect_computer") {
      row.appendChild(btn(a.kind === "connect_computer" ? "Connect a computer" : "Connect account", "primary", "main", function () {
        (a.url ? openLink(a.url) : Promise.reject()).catch(function () { say("Open Allternit to connect.", true); });
      }));
    }
    var lu = launchUrl();
    if (lu) row.appendChild(btn("Open " + appLabel(), "", "launch", function () { openLink(lu).catch(function () { say("Could not open the link.", true); }); }));
    if (row.children.length) p.appendChild(row);
    var note = S.runtime && S.runtime.connect && S.runtime.connect.note;
    if (note && note !== c.message) p.appendChild(el("div", "why", note));
    host.appendChild(p);
  }

  /* ---- task chip, Pause chain and Resume (4e) ---- */
  function taskChain() { var t = S.session && S.session.task; return (t && t.chain) || null; }
  function renderTaskChip() {
    var t = S.session && S.session.task;
    if (!t || !t.title) return null;
    var row = el("div", "tchip rc-taskchip"), pill = el("span", "pill"), ch = t.chain;
    pill.appendChild(el("span", null, "Task")); pill.appendChild(el("span", "tt", t.title));
    row.appendChild(pill);
    if (ch) {
      var hop = el("span", "pill" + (ch.limit && ch.hops >= ch.limit ? " bad" : ""), "hop " + ch.hops + " of " + ch.limit);
      row.appendChild(hop);
      if (ch.paused) row.appendChild(el("span", "pill bad", "Chain paused"));
    }
    if (t.blocked && t.blocked.reason) row.appendChild(el("span", "pill bad", t.blocked.reason === "hop_limit" ? "Blocked: hop limit" : "Blocked"));
    return row;
  }
  function actChain() {
    var ch = taskChain(); if (!ch || S.busy.chain) return;
    var act = ch.paused ? "resume" : "pause";
    function apply(c) { if (S.session && S.session.task) S.session.task.chain = c; S.busy.chain = false; say(c.paused ? "Chain paused. Pending handoffs stop." : "Chain resumed."); }
    if (S.dev) { S.busy.chain = true; return apply({ id: ch.id, hops: ch.hops, limit: ch.limit, paused: !ch.paused }); }
    S.busy.chain = true; say(act === "pause" ? "Pausing…" : "Resuming…");
    callTool(TOOLS.chain, { runtimeSessionId: sid(), action: act, chainId: ch.id }).then(function (d) {
      apply((d && d.chain) || { id: ch.id, hops: ch.hops, limit: ch.limit, paused: !ch.paused });
    }).catch(function () { S.busy.chain = false; say("Could not " + act + " the chain. Try again.", true); });
  }

  /* ---- skin: look.desktop.skin.css (the generator inlines skins/<id>.css), scoped to [data-vendor] ---- */
  function applySkinCss() {
    var sk = skinOn(), css = (sk && sk.css) || "", st = document.getElementById("rc-skin");
    if (!css) { if (st) st.parentNode.removeChild(st); return; }
    css = css.replace(/:host\(\[data-theme=("(?:light|dark)")\]\)/g, ':root[data-theme=$1]').replace(/:host\b/g, ":root");
    if (!st) { st = document.createElement("style"); st.id = "rc-skin"; document.head.appendChild(st); }
    if (st.textContent !== css) st.textContent = css;
  }

  function renderBanner(t, host) {
    if (t.big) {
      var big = el("div", "big");
      if (t.big.parts) t.big.parts.forEach(function (p) { big.appendChild(el("span", role(p[1]), p[0])); });
      else {
        big.textContent = t.big.text || "";
        var g = t.big.grad;
        if (g && g.length > 1) { big.style.backgroundImage = "linear-gradient(90deg," + g.join(",") + ")"; big.style.webkitBackgroundClip = "text"; big.style.backgroundClip = "text"; big.style.color = "transparent"; }
        else if (g) big.style.color = g[0];
      }
      host.appendChild(big);
    }
    var lines = (t.banner || []).filter(function (l) { return hasText(l); });
    if (!lines.length) return;
    var wrap = el("div", t.bannerBox ? "box" : "");
    lines.forEach(function (l) { wrap.appendChild(tokLine(l, "", "", "art")); });
    host.appendChild(wrap);
  }

  function renderItem(t, it, last) {
    var style = t.userStyle || "plain";
    var app = t.kind === "app";
    if (it.kind === "user") {
      var u = el("div", "item user rc-user ln " + style);
      if (t.prompt && !app) u.appendChild(el("span", "r-ac", t.prompt + " "));
      u.appendChild(el("span", "t rc-user-text", it.text));
      return u;
    }
    if (it.kind === "step") {
      var running = it.status && it.status !== "done" && it.status !== "error";
      var tpl = (t.steps && t.steps[it.tool]) || null;
      var box = el("div", "item step rc-step" + (app ? " app" : "") + (t.stepBox ? " boxed" : "") + (running ? " run" : ""));
      var lines = tpl || (app ? [[[(it.tool || "Tool") + " ", "mu"], ["{a}", "mu"], [it.result ? " · {r}" : "", "mu"]]] : null) || [[[(t.answerGlyph || "⏺") + " ", "ok"], [(it.tool || "Tool") + "(", "b"], ["{a}", "fg"], [")", "b"]], [["  ⎿  ", "mu"], ["{r}", "mu"]]];
      lines.forEach(function (ln, i) {
        if (running && i > 0) return;
        var d = tokLine(ln.map(function (p) { return [p[0], it.status === "error" && i === 0 && p[1] === "ok" ? "err" : p[1]]; }), it.arg, it.result);
        if (i === 0 && running) { var f = d.firstChild; if (f) f.className += " gl"; }
        if (i > 0 && !d.textContent.trim()) return;
        box.appendChild(d);
      });
      var skS = skinOn();
      if (skS && skS.stepStatus && !running) box.appendChild(el("span", "rc-step-status", it.status === "error" ? "Failed" : skS.stepStatus));
      return box;
    }
    if (it.kind === "approval") return renderApproval(it, last);
    if (it.kind === "task") return renderTask(it);
    if (it.kind === "handoff") return renderHandoff(it);
    if (it.kind === "artifact") { var ar = el("div", "item notice"); ar.textContent = "File: " + (it.name || "untitled"); return ar; }
    if (it.kind === "error") {
      var e = el("div", "item ln r-err"); e.textContent = it.text || "Something went wrong."; return e;
    }
    if (it.kind === "notice") return renderNotice(it);
    if (it.kind === "note") { var nt = el("div", "item notice"); nt.textContent = it.text || ""; return nt; }
    // text (assistant answer)
    var a = el("div", "item text rc-bot ln" + (app ? " app" : ""));
    if (!app) a.appendChild(el("span", "r-" + (t.answerRole || "fg") + " gl", (t.answerGlyph || "⏺") + " "));
    a.appendChild(el("span", it.final ? "" : "r-fg", it.text));
    var chip0 = srcChip(it); if (chip0) a.appendChild(chip0);
    var skA = skinOn();
    if (skA && skA.avatar) {
      var br = el("div", "item rc-botrow"), av = el("span", "rc-avatar"); av.setAttribute("aria-hidden", "true");
      if (skA.avatar === "mark") av.appendChild(mark(t)); else av.appendChild(el("i", "rc-dot"));
      a.className = a.className.replace("item ", ""); br.appendChild(av); br.appendChild(a); return br;
    }
    return a;
  }

  function renderInput(t, disabled, placeholder) {
    var style = t.input || "line";
    var row = el("div", "inrow rc-composer " + style + (t.inputRole === "fg" ? " inrole-fg" : ""));
    var g = t.kind === "app" ? "" : t.inputGlyph != null ? t.inputGlyph : (t.prompt || "❯");
    if (g) row.appendChild(el("span", "gl", g));
    var inp = el("input");
    inp.type = "text"; inp.id = "rc-in";
    inp.setAttribute("autocomplete", "off"); inp.setAttribute("autocapitalize", "off"); inp.setAttribute("spellcheck", "false");
    inp.setAttribute("aria-label", "Message to " + ((S.runtime && S.runtime.name) || "the runtime"));
    inp.setAttribute("enterkeyhint", "send");
    inp.placeholder = placeholder;
    inp.disabled = !!disabled;
    inp.addEventListener("keydown", function (ev) {
      if (ev.key !== "Enter" || ev.isComposing) return;
      var v = inp.value.trim();
      if (!v) return;
      inp.value = "";
      submit(v);
    });
    inp.className = "rc-input";
    var skC = skinOn();
    if (skC) {
      if (skC.placeholder && !disabled && placeholder === (t.placeholder || "Message " + rtName())) inp.placeholder = skinText(skC.placeholder);
      if (skC.composerLeft) row.insertBefore(el("span", "rc-comp-left", skC.composerLeft), row.firstChild);
    }
    row.appendChild(inp);
    if (skC) {
      (skC.composerRight || []).forEach(function (g) { row.appendChild(el("span", "rc-comp-right", g)); });
      if (skC.send) {
        var sb = el("button", "rc-send", skC.send); sb.type = "button"; sb.setAttribute("aria-label", "Send message"); sb.disabled = !!disabled;
        sb.addEventListener("click", function () { var v = inp.value.trim(); if (!v) return; inp.value = ""; submit(v); });
        row.appendChild(sb);
      }
    }
    return row;
  }

  function renderFooter(t) {
    var f = t.footer;
    if (!f) return null;
    var d = el("div", "foot rc-footer");
    var l = f.l ? tokLine(f.l) : el("div"), r = f.r ? tokLine(f.r) : null;
    l.style.minHeight = "0"; d.appendChild(l);
    if (r) { r.style.minHeight = "0"; d.appendChild(r); }
    return d;
  }

  /* ---- actions ---- */
  function btn(label, cls, fid, onClick, aria) {
    var b = el("button", "btn rc-btn rc-btn-" + fid + (cls ? " " + cls : ""), label);
    b.type = "button"; b.setAttribute("data-fid", fid);
    if (aria) b.setAttribute("aria-label", aria);
    b.addEventListener("click", onClick);
    return b;
  }
  function say(m, err) { S.msg = m || ""; S.msgErr = !!err; render(); }
  function openLink(url) {
    return request("ui/open-link", { url: url });
  }
  /* SKIN: runtime.look.desktop.skin (skins/<id>.json). Only in the App look. */
  function skin() { var d = S.runtime && S.runtime.look && S.runtime.look.desktop; return (d && d.skin) || null; }
  function skinOn() { return lookKey() === "desktop" ? skin() : null; }
  function skinText(s) { return String(s == null ? "" : s).replace(/\{name\}/g, rtName()); }
  function rtName() { return (S.runtime && S.runtime.name) || (S.session && S.session.name) || "this runtime"; }
  function sid() { return S.session && S.session.id; }

  function actOpenTerminal() {
    if (S.busy.term) return;
    if (S.dev) return say("Dev fixture: Open in terminal would call runtime_session_terminal, then ui/open-link.");
    S.busy.term = true; say("Opening the terminal…");
    callTool(TOOLS.terminal, { runtimeSessionId: sid(), cols: 100, rows: 30 }).then(function (d) {
      var id = d && (d.terminalId || (d.session && d.session.terminalId));
      if (!id) throw new Error("no terminal");
      if (d.session) S.session = d.session;
      S.driver = "terminal";
      return openLink(terminalLink(id)).then(function () { S.busy.term = false; say("Opened in the Code terminal."); });
    }).catch(function () {
      S.busy.term = false;
      say("Open Allternit to use the terminal.", true);
    });
  }
  function actLook() {
    S.view = null;
    var to = lookKey() === "desktop" ? "terminal" : "desktop";
    if (S.session) S.session.look = to;
    S.msg = ""; render();
    if (S.dev) return;
    callTool(TOOLS.look, { runtimeSessionId: sid(), look: to }).then(function (d) {
      if (d && d.session) { S.session = d.session; render(); }
    }).catch(function () {
      if (S.session) S.session.look = to === "desktop" ? "terminal" : "desktop";
      say("Could not switch the look. Try again.", true);
    });
  }
  function actStop() {
    if (S.busy.stop) return;
    S.busy.stop = true;
    if (S.dev) { S.busy.stop = false; S.state = "idle"; return say("Stopped. The session stays; send a message to pick it up."); }
    callTool(TOOLS.stop, { runtimeSessionId: sid() }).then(function (d) {
      S.busy.stop = false;
      if (d && d.session) { S.session = d.session; S.state = d.session.state || "idle"; } else S.state = "idle";
      say("Stopped. The session stays; send a message to pick it up.");
    }).catch(function () { S.busy.stop = false; say("Could not stop it. Try again.", true); });
  }
  function actExpand() {
    var to = S.full ? "inline" : "fullscreen";
    request("ui/request-display-mode", { mode: to }).then(function (r) {
      S.full = ((r && r.mode) || to) === "fullscreen"; render();
    }).catch(function () { say("This host cannot expand the card.", true); });
  }
  function actCopy(text) {
    function ok() { say("Copied."); }
    function fallback() {
      var ta = el("textarea"); ta.value = text; ta.setAttribute("readonly", ""); ta.style.position = "fixed"; ta.style.opacity = "0";
      document.body.appendChild(ta); ta.select();
      var done = false; try { done = document.execCommand("copy"); } catch (e) {}
      document.body.removeChild(ta);
      done ? ok() : say("Select the command and copy it.", true);
    }
    if (navigator.clipboard && navigator.clipboard.writeText) navigator.clipboard.writeText(text).then(ok, fallback); else fallback();
  }

  var REASON = {
    not_signed_in: "Installed, but not signed in.",
    no_computer: "No computer is connected to this account. Runtimes run on your computer.",
    launch_only: "",
    refused: "This computer refused the request."
  };
  function connectInfo() {
    var rt = (S.runtime && S.runtime.connect) || {}, c = (S.session && S.session.connect) || {};
    return { c: c, rt: rt, kind: rt.kind || "" };
  }
  function platformLaunch(rt) {
    var l = rt.launch || {};
    return l.mac || l.web || l.win || null;
  }
  /* One line for a launch-only runtime: where it runs, and that Allternit can't drive it. */
  function launchLine(c) {
    var app = S.runtime && S.runtime.desktopApp && S.runtime.desktopApp.name;
    if (!app) { var m = /runs in (?:the )?(.+?) app\b/i.exec(c.message || ""); app = m && m[1]; }
    return (app ? "Runs in the " + app + " app." : "Runs in its own app.") + " Allternit can't drive it.";
  }
  function renderConnect(host) {
    var info = connectInfo(), c = info.c, a = c.action || {}, name = rtName();
    var launchOnly = c.reason === "launch_only" || a.kind === "launch" && info.kind === "launch";
    var p = el("div", "panel rc-panel");
    p.setAttribute("data-panel", launchOnly ? "launch_only" : "connect");
    p.appendChild(el("div", "msg", launchOnly ? launchLine(c) : c.message || "This runtime is not connected."));
    if (isGateway() && !launchOnly) { renderVendorConnect(host, c); return; }
    var why = launchOnly ? "" : (REASON[c.reason] || "");
    if (why && (c.message || "").indexOf(why.slice(0, 22)) !== 0) p.appendChild(el("div", "why", why));
    if (launchOnly) {
      var pv = c.preview && c.preview.image;
      if (pv) {
        var im = el("img", "pv"); im.alt = (c.preview.label || "Preview") + " of " + name; im.src = pv;
        im.addEventListener("error", function () { if (im.parentNode) im.parentNode.removeChild(im); });
        p.appendChild(im);
      }
      var url = a.url || platformLaunch(info.rt);
      if (url) {
        var row = el("div", "btns");
        row.appendChild(btn("Open " + name, "primary", "launch", function () { openLink(url).catch(function () { say("Could not open the link.", true); }); }));
        p.appendChild(row);
      }
      host.appendChild(p);
      return;
    }
    /* One field (CONTRACT D, step 16): runtime.installCommand, filled by the server from the catalog install recipe. */
    var cmd = (S.runtime && S.runtime.installCommand) || "";
    if (cmd && (a.kind === "install" || c.reason === "not_installed")) {
      var box = el("div", "cmd");
      var code = el("code", null, cmd); code.setAttribute("aria-label", "Install command");
      box.appendChild(code);
      box.appendChild(btn("Copy", "", "copy", function () { actCopy(cmd); }, "Copy the install command"));
      p.appendChild(box);
    }
    var row2 = el("div", "btns");
    var app = S.runtime && S.runtime.desktopApp;
    var appUrl = platformLaunch(info.rt);
    if (app && app.has === true && appUrl) {
      row2.appendChild(btn("Open " + (app.name || name), "", "app", function () { openLink(appUrl).catch(function () { say("Could not open the app.", true); }); }));
    }
    if (a.url) {
      var label = a.kind === "install" ? "Install " + name : a.kind === "connect_computer" ? "Connect a computer" :
        a.kind === "sign_in" ? "Sign in" : (info.kind === "acp" || info.kind === "mcp") ? "Connect" : "Continue";
      var main = btn(label, "primary", "main", function () { openLink(a.url).catch(function () { say("Could not open the link.", true); }); });
      row2.insertBefore(main, row2.firstChild);
    } else if (info.kind === "acp" || info.kind === "mcp") {
      row2.insertBefore(btn("Connect", "primary", "main", function () { say(info.rt.note || "Connect " + name + " from its settings."); }), row2.firstChild);
    }
    if (row2.children.length) p.appendChild(row2);
    if (info.rt.note && info.rt.note !== c.message) p.appendChild(el("div", "why", info.rt.note));
    host.appendChild(p);
  }

  /* The vendor's official icon, or the chosen avatar (session.avatar) with the official icon as a corner badge. */
  function officialMark() {
    var m = el("span", "mark rc-mark"), logo = S.runtime && S.runtime.logo;
    if (logo) { var i = el("img"); i.alt = ""; i.src = logo; i.addEventListener("error", function () { if (i.parentNode) m.removeChild(i); m.textContent = rtName().charAt(0).toUpperCase(); }); m.appendChild(i); }
    else m.textContent = rtName().charAt(0).toUpperCase();
    m.setAttribute("aria-hidden", "true");
    return m;
  }
  function avatarSrc(choice) {
    var av = S.session && S.session.avatar, la = S.runtime && S.runtime.look && S.runtime.look.avatar;
    if (av && av.src) return av.src;
    return (la && la.sprites && la.sprites[choice]) || null;
  }
  function mark(t) {
    var av = S.session && S.session.avatar, ch = av && av.choice;
    if (!ch || ch === "official") return officialMark();
    var wrap = el("span", "mk"), m = el("span", "mark av rc-pick"), src = avatarSrc(ch);
    if (src) { var im = el("img"); im.alt = ""; im.src = src; im.addEventListener("error", function () { if (im.parentNode) m.removeChild(im); m.textContent = rtName().charAt(0).toUpperCase(); }); m.appendChild(im); }
    else m.textContent = rtName().charAt(0).toUpperCase();
    m.setAttribute("aria-hidden", "true"); wrap.appendChild(m);
    if (av.badge !== false) { var bd = el("span", "mbadge"); bd.setAttribute("aria-hidden", "true"); var om = officialMark(); om.className = "mbadge-in"; om.style.cssText = "width:100%;height:100%;display:flex;align-items:center;justify-content:center;border-radius:0;background:transparent"; bd.appendChild(om); wrap.appendChild(bd); }
    return wrap;
  }
  function lastLine() {
    var items = S.items.concat(S.local);
    for (var i = items.length - 1; i >= 0; i--) {
      var it = items[i];
      if (it.kind === "text" || it.kind === "user" || it.kind === "error") return it.text || "";
      if (it.kind === "step") return (it.tool || "") + " " + (it.arg || "");
    }
    return S.state === "connect" ? ((S.session && S.session.connect && S.session.connect.message) || "") : "";
  }
  function isOldAnchor() {
    return !S.expanded && S.anchorSeq != null && S.session && S.session.anchorSeq != null && S.anchorSeq < S.session.anchorSeq;
  }
  function renderAnchor() {
    var name = rtName(), st = S.state;
    var card = el("section", "card"); card.setAttribute("aria-label", name + " session, collapsed");
    var b = el("button", "anchor"); b.type = "button"; b.setAttribute("data-fid", "anchor");
    b.setAttribute("aria-expanded", "false");
    b.setAttribute("aria-label", "Expand " + name + " session, " + (stLabel(st)));
    b.appendChild(mark());
    b.appendChild(el("span", "nm", name));
    var chip = el("span", "state rc-status " + st); chip.appendChild(el("span", "dot rc-status-dot")); chip.appendChild(el("span", null, stLabel(st)));
    b.appendChild(chip);
    b.appendChild(el("span", "last", lastLine()));
    b.addEventListener("click", function () { S.expanded = true; render(); var x = root.querySelector('[data-fid="expand"],[data-fid="main"]'); if (x) x.focus(); });
    card.appendChild(b); root.appendChild(card);
  }

  function renderActions(t) {
    var st = S.state, row = el("div", "btns rc-actions"); row.setAttribute("role", "group"); row.setAttribute("aria-label", rtName() + " actions");
    var name = rtName();
    var canTerm = st !== "connect" && st !== "starting" && st !== "failed";
    var gw = isGateway();
    if (canTerm && !gw) row.appendChild(btn("Open in terminal", "", "term", actOpenTerminal, "Open " + name + " in the Code terminal"));
    if (canTerm && gw) { var lu = launchUrl(); if (lu) row.appendChild(btn("Open " + appLabel(), "", "open", function () { openLink(lu).catch(function () { say("Could not open " + name + ".", true); }); }, "Open " + appLabel())); }
    var ch = taskChain();
    if (ch && st !== "connect") row.appendChild(btn(ch.paused ? "Resume" : "Pause chain", ch.paused ? "primary" : "", "chain", actChain, ch.paused ? "Resume the handoff chain" : "Pause the handoff chain"));
    if (hasBoth()) {
      var toDesk = lookKey() !== "desktop";
      row.appendChild(btn(toDesk ? "Desktop look" : "CLI look", "", "look", actLook, toDesk ? "Show the desktop app look" : "Show the CLI look"));
    }
    if (st === "live" && !gw) row.appendChild(btn("Stop", "danger", "stop", actStop, "Stop " + name));
    row.appendChild(el("span", "sp"));
    row.appendChild(btn(S.full ? "Collapse" : "Expand", "", "expand", actExpand, S.full ? "Return the card to its place in the chat" : "Expand the card to full screen"));
    return row;
  }

  function render() {
    var t = applyTokens();
    var st = S.state;
    var name = (S.runtime && S.runtime.name) || (S.session && S.session.name) || "Runtime";
    var scrollEl = root.querySelector(".scroll");
    var prevTop = scrollEl ? scrollEl.scrollTop : 0;
    var ae = document.activeElement;
    var hadFocus = ae && ae.id === "rc-in", liveFocus = ae && ae.id === "rc-live";
    var draft = hadFocus ? ae.value : "";
    var focusFid = ae && ae.getAttribute && ae.getAttribute("data-fid");
    root.textContent = "";
    if (isOldAnchor()) { renderAnchor(); if (focusFid === "anchor") { var an = root.querySelector(".anchor"); if (an) an.focus(); } reportSize(); return; }

    var card = el("section", "card rc-card" + (t.kind === "app" ? " app" : ""));
    card.setAttribute("aria-label", name + " session");
    var sk0 = skinOn();
    if (sk0) {
      card.setAttribute("data-vendor", sk0.id || (S.runtime && S.runtime.id) || "");
      if (sk0.header) card.setAttribute("data-header", sk0.header);
      Object.keys(sk0.vars || {}).forEach(function (k) { card.style.setProperty(k, sk0.vars[k]); });
    }
    applySkinCss();
    var head = el("div", "head rc-header");
    var who = el("div", "who rc-who"); who.appendChild(mark(t)); who.appendChild(el("div", "name rc-name", name));
    if (t.kind === "app" && t.header) who.appendChild(el("span", "sub rc-sub", t.header));
    head.appendChild(who);
    var chip = el("span", "state rc-status " + st);
    chip.appendChild(el("span", "dot rc-status-dot")); chip.appendChild(el("span", null, stLabel(st)));
    var hr = el("div", "hright rc-hright");
    if (views().length > 1) {
      var cv = curView(), vb = el("button", "vcap rc-viewcap", VIEW_LABEL[cv] + " \u21c5"); vb.type = "button"; vb.setAttribute("data-fid", "view");
      vb.setAttribute("aria-label", "Switch view, now " + VIEW_LABEL[cv]);
      vb.addEventListener("click", actView); hr.appendChild(vb);
    }
    hr.appendChild(chip);
    head.appendChild(hr);
    card.appendChild(head);
    var tchip = st !== "connect" ? renderTaskChip() : null;
    if (tchip) card.appendChild(tchip);
    var sbox = renderStatusBox();
    if (sbox) card.appendChild(sbox);

    var body = el("div", "scroll rc-body" + (curView() === "live" && st !== "connect" ? " live" : ""));
    body.setAttribute("role", "log"); body.setAttribute("aria-live", "polite");
    body.setAttribute("tabindex", "0"); body.setAttribute("aria-label", name + " transcript");
    if (st === "connect") {
      renderConnect(body);
      card.appendChild(body);
    } else {
      if (curView() === "live") {
        renderLive(body);
      } else if (S.driver === "terminal" && S.screen && S.screen.rows) {
        var pre = el("pre", "screen");
        var rows = S.screen.rows, cur = S.screen.cursor;
        rows.forEach(function (row, i) {
          var line = el("div", "ln art"); line.style.whiteSpace = "pre-wrap";
          if (cur && cur[0] === i && st === "live") {
            var col = Math.min(cur[1], row.length);
            line.appendChild(document.createTextNode(row.slice(0, col)));
            line.appendChild(el("span", "cur", row.charAt(col) || " "));
            line.appendChild(document.createTextNode(row.slice(col + 1)));
          } else line.textContent = row || " ";
          pre.appendChild(line);
        });
        body.appendChild(pre);
      } else {
        renderBanner(t, body);
        var items = S.items.concat(S.local);
        var skI = skinOn(), lastRole = null;
        if (skI && skI.stampTop) { var st0 = el("div", "rc-stamp rc-stamp-top"); st0.appendChild(el("span", "rc-stamp-label", skI.stampTop)); body.appendChild(st0); }
        items.forEach(function (it, i) {
          if (skI && (skI.stamp || skI.newRule)) {
            var rl = it.kind === "user" ? "u" : it.kind === "text" ? "b" : null;
            if (rl && rl !== lastRole) {
              if (lastRole === "u" && rl === "b" && skI.newRule) { var nr = el("div", "rc-stamp rc-new"); nr.setAttribute("role", "separator"); nr.appendChild(el("span", "rc-rule")); nr.appendChild(el("span", "rc-stamp-label", "New")); nr.appendChild(el("span", "rc-rule")); body.appendChild(nr); }
              else if (lastRole && skI.stamp) { var sp = el("div", "rc-stamp"); sp.appendChild(el("span", "rc-rule")); sp.appendChild(el("span", "rc-stamp-label", skI.stamp)); sp.appendChild(el("span", "rc-rule")); body.appendChild(sp); }
              lastRole = rl;
            }
          }
          body.appendChild(renderItem(t, it, i));
        });
        var alb = renderAllows(); if (alb) body.appendChild(alb);
        if (st === "starting") body.appendChild(el("div", "note", "Starting " + name + "…"));
        if (st === "failed") {
          var c = (S.session && S.session.connect) || {};
          body.appendChild(el("div", "note err", c.message || "This session could not start. Nothing was sent."));
        }
        if (st === "idle" && S.session && S.session.resume === "none")
          body.appendChild(el("div", "note", "This tool cannot resume the old session. A new one starts when you send."));
      }
      card.appendChild(body);
      var dis = st === "starting" || st === "failed" || st === "connecting" || st === "blocked" || st === "paused";
      var ph = st === "paused" ? "Paused" : st === "blocked" ? "Blocked" : st === "connecting" ? "Connecting to " + name + "\u2026" : st === "idle" ? "Pick up where you left off…" : st === "starting" ? "Waiting for " + name + " to start…" : st === "failed" ? "Not running" : (t.placeholder || "Message " + name);
      if (S.driver !== "terminal" || !S.screen) card.appendChild(renderInput(t, dis, ph));
      else card.appendChild(renderInput(t, dis, ph));
      var foot = renderFooter(t);
      if (foot) card.appendChild(foot);
      var vi = S.session && S.session.via, gwi = S.session && S.session.gateway;
      if (vi) card.appendChild(el("div", "via rc-via", "via your " + (vi.account || rtName()) + " account" + (vi.computer ? " \u00b7 on " + vi.computer : "")));
      else if (gwi && gwi.guarantee && gwi.guarantee !== "exact")
        card.appendChild(el("div", "via rc-via", "via your " + rtName() + " account \u00b7 " + (gwi.guarantee === "read_only" ? "read only" : "best effort") + (gwi.verified ? ", checked " + gwi.verified : ", not checked live")));
    }
    var ml = el("div", "msgline rc-msgline" + (S.msgErr ? " err" : "")); ml.setAttribute("role", "status"); ml.setAttribute("aria-live", "polite");
    ml.textContent = S.msg; if (!S.msg) ml.className += " sr";
    card.appendChild(ml);
    card.appendChild(renderActions(t));
    root.appendChild(card);

    if (S.pinned) body.scrollTop = body.scrollHeight; else body.scrollTop = prevTop;
    body.addEventListener("scroll", function () { S.pinned = body.scrollTop + body.clientHeight >= body.scrollHeight - 8; });
    if (focusFid) { var f2 = root.querySelector('[data-fid="' + focusFid + '"]'); if (f2) f2.focus(); }
    if (liveFocus) { var lw = document.getElementById("rc-live"); if (lw && lw.tabIndex >= 0) lw.focus({ preventScroll: true }); }
    syncCountdown(); syncFrames();
    if (hadFocus) { var i2 = document.getElementById("rc-in"); if (i2 && !i2.disabled) { i2.value = draft; i2.focus(); } }
    reportSize();
  }

  var lastH = 0;
  function reportSize() {
    var h = Math.ceil(document.documentElement.scrollHeight), w = Math.ceil(document.documentElement.scrollWidth);
    if (h === lastH) return;
    lastH = h;
    notify("ui/notifications/size-changed", { width: w, height: h });
  }

  /* ---- state ---- */
  function ingest(data) {
    if (!data) return;
    var ses = data.session || null;
    if (ses) { S.session = ses; S.state = ses.state || S.state; S.driver = ses.driver || S.driver; }
    if (data.runtime) S.runtime = data.runtime;
    var ev = data.events || (Array.isArray(data.items) || data.screen !== undefined ? data : null);
    var items = (data.items && !data.events) ? data.items : null;
    if (ev) {
      if (ev.state) S.state = ev.state;
      if (ev.driver) S.driver = ev.driver;
      if (ev.seq != null) S.seq = Math.max(S.seq, ev.seq);
      if (ev.screen !== undefined) S.screen = ev.screen;
      if (S.session) {
        ["connect", "pause", "block"].forEach(function (k) { if (ev[k] !== undefined && ev !== data.session) S.session[k] = ev[k]; });
        if (ev.window && typeof ev.window === "object" && S.session.window) S.session.window.available = ev.window.available !== false;
      }
      items = ev.items || items;
    }
    if (!S.dev && S.session && isGateway() && !S.allowsAsked) { S.allowsAsked = true; setTimeout(loadAllows, 0); }
    if (items && items.length) {
      var have = {};
      S.items.forEach(function (x) { if (x.seq != null) have[x.seq] = true; });
      items.forEach(function (x) {
        if (x.seq != null && have[x.seq]) {
          S.items = S.items.map(function (y) { return y.seq === x.seq ? x : y; });
        } else {
          S.items.push(x);
          if (x.kind === "notice" && x.code === "standing_allow" && !S.dev) setTimeout(loadAllows, 0);
        }
        if (x.kind === "user") S.local = S.local.filter(function (l) { return l.text !== x.text; });
      });
      S.items.sort(function (a, b) { return (a.seq == null ? 1e12 : a.seq) - (b.seq == null ? 1e12 : b.seq); });
    }
  }

  function submit(text) {
    S.local.push({ kind: "user", text: text, local: true });
    S.pinned = true;
    if (S.state === "idle") S.state = "live";
    render();
    if (S.dev) return;
    callTool(TOOLS.send, { runtimeSessionId: S.session && S.session.id, text: text }).then(function (d) {
      if (d) { ingest(d); render(); }
    }).catch(function () {
      S.local = S.local.filter(function (l) { return l.text !== text; });
      S.items.push({ kind: "error", text: "That message did not send. Try again." });
      render();
    });
  }

  /* long-poll: the host answers when something changes or after POLL_WAIT_MS */
  function poll() {
    if (S.polling || S.dead || !S.session || !S.session.id) return;
    S.polling = true;
    var fails = 0;
    (function loop() {
      if (S.dead) { S.polling = false; return; }
      if (document.hidden) { setTimeout(loop, 1500); return; }
      callTool(TOOLS.events, { runtimeSessionId: S.session.id, sinceSeq: S.seq, waitMs: POLL_WAIT_MS }).then(function (d) {
        fails = 0;
        if (d) { ingest(d); render(); }
        setTimeout(loop, 50);
      }).catch(function () {
        fails++;
        if (fails > 6) { S.polling = false; return; }
        setTimeout(loop, Math.min(15000, 1000 * Math.pow(2, fails)));
      });
    })();
  }

  /* ---- host ---- */
  function setTheme(th) {
    document.documentElement.setAttribute("data-theme", th === "dark" ? "dark" : "light");
    document.documentElement.style.colorScheme = th === "dark" ? "dark" : "light";
  }
  function applyHost(result) {
    var ctx = result && result.hostContext;
    if (!ctx) return;
    if (ctx.theme) { S.themeFromHost = true; setTheme(ctx.theme); }
    if (S.session || S.runtime) render();
  }

  window.addEventListener("message", function (event) {
    if (event.source !== window.parent) return;
    var msg = event.data;
    if (!msg || msg.jsonrpc !== "2.0") return;
    if (msg.id !== undefined && !msg.method) {
      var p = pending[msg.id];
      if (p) { delete pending[msg.id]; msg.error ? p.reject(msg.error) : p.resolve(msg.result); }
      return;
    }
    if (msg.method === "ui/notifications/tool-result") {
      var sc = (msg.params || {}).structuredContent;
      if (sc) { ingest(sc); render(); poll(); }
    } else if (msg.method === "ui/notifications/tool-input") {
      var args = (msg.params || {}).arguments || {};
      if (args.anchorSeq != null) { S.anchorSeq = args.anchorSeq; if (S.session) render(); }
    } else if (msg.method === "ui/notifications/host-context-changed") {
      applyHost({ hostContext: msg.params });
    } else if (msg.method === "ui/resource-teardown" && msg.id !== undefined) {
      S.dead = true; WIN.token++; WIN.running = false;
      send({ jsonrpc: "2.0", id: msg.id, result: {} });
    }
  });

  document.addEventListener("visibilitychange", syncFrames);
  if (window.ResizeObserver) new ResizeObserver(reportSize).observe(document.documentElement);

  var reduce = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  if (reduce) document.documentElement.setAttribute("data-reduced-motion", "1");
  if (window.matchMedia && window.matchMedia("(prefers-color-scheme: light)").matches) setTheme("light"); else setTheme("dark");

  var fx = devFixture();
  if (fx) {
    S.dev = true;
    var th = /[?&]theme=(dark|light)/.exec(window.location.search);
    if (th) setTheme(th[1]);
    if (fx.anchorSeq != null) S.anchorSeq = fx.anchorSeq;
    if (fx.expanded) S.expanded = true;
    ingest(fx);
    if (Array.isArray(fx.allows)) S.allows = fx.allows;
    if (fx.decisions) Object.keys(fx.decisions).forEach(function (k) { DEC[k] = fx.decisions[k]; });
    if (fx.window && fx.window.unavailable === "frames_unavailable") S.winMin = true;
    else if (fx.window && fx.window.data) S.win = { rev: fx.window.rev, src: "data:" + (fx.window.mime || "image/jpeg") + ";base64," + fx.window.data, width: fx.window.width || 1280, height: fx.window.height || 800, at: fx.window.at || null, input: fx.window.input || null };
    if (/[?&]view=(live|app|cli)/.test(window.location.search)) S.view = /[?&]view=(live|app|cli)/.exec(window.location.search)[1];
    render();
    return;
  }

  render();
  request("ui/initialize", {
    appInfo: { name: "allternit-runtime-card", version: "1.0.0" },
    appCapabilities: {},
    protocolVersion: "2026-01-26"
  }).then(function (result) {
    applyHost(result);
    notify("ui/notifications/initialized");
  }).catch(function () {});
})();
</script>
</body>
</html>
"""##
    static let grokBot = ##"""
{
  "_about": "Grok Bot (xAI) via the desktop app lane (CDP). Primary session is needs_approval with the allow3 variant. stateExamples hold one session per other state.",
  "session": {
    "id": "rs_grok01",
    "runtimeId": "grok-bot",
    "name": "Grok Bot",
    "host": {
      "sessionId": "ses_host_1",
      "kind": "chat"
    },
    "sessionId": "ses_child_ok01",
    "state": "needs_approval",
    "connect": null,
    "driver": "gateway",
    "terminalId": null,
    "resumable": false,
    "resume": "none",
    "vendorSessionId": null,
    "look": "desktop",
    "looks": [
      "desktop",
      "window"
    ],
    "avatar": {
      "choice": "official",
      "badge": false
    },
    "banner": {
      "version": "",
      "model": "",
      "plan": "Your account",
      "cwd": "~"
    },
    "gateway": {
      "pack": "xai",
      "profileId": "xai-browser",
      "adapterId": "grok-bot",
      "accountBindingId": "pab_grok01",
      "vendorBotId": "bot_scout",
      "threadId": "thr_grok01",
      "externalAgentId": "grok-bot:Scout",
      "agentName": "Scout",
      "host": {
        "kind": "this_device",
        "runtimeId": null,
        "online": true
      },
      "lane": {
        "browser": "app",
        "offscreen": true,
        "profile": null
      },
      "guarantee": "best_effort",
      "verified": null,
      "sources": [
        "lane",
        "mcp"
      ]
    },
    "window": {
      "kind": "cdp",
      "available": true,
      "reason": null,
      "input": {
        "supported": true,
        "via": "cdp_input"
      }
    },
    "pause": null,
    "block": null,
    "seq": 8,
    "anchorSeq": 2,
    "createdAt": "2026-12-04T14:40:00Z",
    "lastActiveAt": "2026-12-04T15:10:00Z"
  },
  "runtime": {
    "id": "grok-bot",
    "name": "Grok Bot",
    "vendor": "xAI",
    "category": "personal",
    "tool": null,
    "more": false,
    "adapter": {
      "kind": "gateway"
    },
    "gateway": {
      "pack": "xai",
      "agentNoun": "bot",
      "agents": "many",
      "consumesMcp": "unverified",
      "mcp": {
        "setup": "connector",
        "status": "unverified",
        "note": "Grok Bot plugins: live gate."
      },
      "profiles": [
        {
          "id": "xai-browser",
          "adapterId": "grok-bot",
          "authType": "browser_session",
          "hosts": [
            "this_device"
          ],
          "window": "cdp",
          "input": true,
          "guarantee": "best_effort",
          "verified": null
        }
      ]
    },
    "connect": {
      "kind": "gateway",
      "launch": {
        "web": "https://grok.com/product/bot"
      },
      "note": "Talks to Grok Bot through your own signed-in account. Open it in the vendor app any time."
    },
    "desktopApp": {
      "has": true,
      "name": "Grok Bot",
      "source": "https://grok.com/product/bot",
      "checked": "2026-12-04"
    },
    "look": {
      "default": "desktop",
      "desktop": {
        "kind": "app",
        "bg": "#1c1c1e",
        "fg": "#ececec",
        "mu": "#8e8e93",
        "ac": "#c9c9ce",
        "ac2": "#c9c9ce",
        "radius": 12,
        "userStyle": "bubble",
        "input": "round",
        "light": {
          "bg": "#f2f2f4",
          "fg": "#1d1d1b",
          "mu": "#6e6e73",
          "ac": "#1c1c1e",
          "ac2": "#1c1c1e",
          "ok": "#1a7f37",
          "err": "#cf222e"
        },
        "skin": {
          "header": "left",
          "newRule": true,
          "stamp": "",
          "stampTop": "Today 2:24 PM",
          "stepStatus": "Done",
          "composerLeft": "+",
          "composerRight": [
            "◉"
          ],
          "send": "↑",
          "placeholder": "Ask {name}",
          "id": "grok-bot"
        }
      },
      "avatar": {
        "default": "official",
        "options": [
          "official",
          "fighter",
          "Bot Mode look: Pip"
        ],
        "official": {
          "icon": "grok-bot"
        }
      },
      "sample": {
        "version": "1.0",
        "model": "xAI",
        "plan": "Your account",
        "cwd": "~"
      }
    },
    "words": {
      "status": {
        "idle": "Ready",
        "working": "Working",
        "needs_approval": "Needs your approval",
        "rate_limited": "Usage limit reached",
        "signed_out": "Sign in",
        "paused": "Paused",
        "blocked": "Needs you",
        "consent": "Not allowed yet",
        "app_open": "App is open",
        "hand_off": "Needs you"
      },
      "approval": {
        "title": "Needs your approval",
        "allow": "Allow once",
        "always": "Always allow",
        "deny": "Deny",
        "approve": "Approve"
      },
      "askFirst": "Ask first",
      "handoff": {
        "title": "Do this in Grok Bot",
        "open": "Open Grok Bot"
      },
      "tasks": {
        "progress": "In progress",
        "scheduled": "Scheduled",
        "done": "Completed"
      },
      "routine": "Routine"
    },
    "approvalStyle": "allow3",
    "installCommand": null
  },
  "events": {
    "seq": 8,
    "state": "needs_approval",
    "driver": "gateway",
    "terminalId": null,
    "items": [
      {
        "seq": 1,
        "kind": "user",
        "text": "Draft an X post about the runtime cards launch and queue it for 9am."
      },
      {
        "seq": 2,
        "kind": "step",
        "tool": "Read",
        "arg": "launch notes",
        "result": "3 key points",
        "status": "done",
        "source": "lane"
      },
      {
        "seq": 3,
        "kind": "step",
        "tool": "Draft",
        "arg": "X post",
        "result": "2 options",
        "status": "done",
        "source": "lane"
      },
      {
        "seq": 4,
        "kind": "text",
        "id": "gw-c1",
        "text": "Here is the draft: “Every bot you use now shows up as a live card in your chat. Same bot, same account, your computer.” I kept it under 240 characters.",
        "final": true,
        "source": "lane",
        "guarantee": "best_effort",
        "untrusted": true,
        "via": null
      },
      {
        "seq": 5,
        "kind": "task",
        "taskId": "tk_gr1",
        "title": "Morning X digest",
        "status": "scheduled",
        "when": null,
        "progress": null,
        "routine": true,
        "schedule": "Weekdays 8:00",
        "needs_approval": false
      },
      {
        "seq": 6,
        "kind": "approval",
        "approvalId": "ap_gr1",
        "authority": "vendor",
        "variant": "allow3",
        "title": "Needs your approval",
        "detail": "“Every bot you use now shows up as a live card in your chat.”",
        "what": "Post to X as @allternit at 9:00",
        "options": [
          {
            "id": "allow_once",
            "label": "Allow once",
            "kind": "approve"
          },
          {
            "id": "allow_always",
            "label": "Always allow",
            "kind": "approve_always"
          },
          {
            "id": "deny",
            "label": "Deny",
            "kind": "deny"
          }
        ],
        "action": null,
        "status": "pending",
        "by": null,
        "source": "lane",
        "guarantee": "best_effort",
        "untrusted": true
      },
      {
        "seq": 7,
        "kind": "step",
        "tool": "Posting",
        "arg": "X as @allternit",
        "result": "",
        "status": "running",
        "source": "mcp"
      },
      {
        "seq": 8,
        "kind": "handoff",
        "linkId": "rl_gr1",
        "direction": "out",
        "peer": {
          "runtimeSessionId": "rs_muse01",
          "name": "Muse"
        },
        "via": "ask_bot",
        "receipts": [
          {
            "state": "sent",
            "at": "2026-12-04T15:09:10Z"
          },
          {
            "state": "delivered",
            "at": "2026-12-04T15:09:12Z"
          }
        ],
        "screened": {
          "flagged": 0
        },
        "traceId": "tr_01",
        "taskId": "task-3f2a-01"
      }
    ],
    "screen": null,
    "connect": null,
    "pause": null,
    "block": null,
    "window": {
      "available": true,
      "rev": 17
    }
  },
  "window": {
    "rev": 17,
    "mime": "image/jpeg",
    "data": "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDABQODxIPDRQSEBIXFRQYHjIhHhwcHj0sLiQySUBMS0dARkVQWnNiUFVtVkVGZIhlbXd7gYKBTmCNl4x9lnN+gXz/2wBDARUXFx4aHjshITt8U0ZTfHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHz/wAARCADIAUADASIAAhEBAxEB/8QAHwAAAQUBAQEBAQEAAAAAAAAAAAECAwQFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1FhByJxFDKBkaEII0KxwRVS0fAkM2JyggkKFhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/8QAHwEAAwEBAQEBAQEBAQAAAAAAAAECAwQFBgcICQoL/8QAtREAAgECBAQDBAcFBAQAAQJ3AAECAxEEBSExBhJBUQdhcRMiMoEIFEKRobHBCSMzUvAVYnLRChYkNOEl8RcYGRomJygpKjU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6goOEhYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4uPk5ebn6Onq8vP09fb3+Pn6/9oADAMBAAIRAxEAPwDl6KK9boA8kor1uigDySivW6KAPJKK9booA8kor1uigDySivW6KAPJKK9booA8kor1uigDySivW6KAPJKK9booA8kor1uigDySivW6KAPJKK9booA8kor1uigDySivW6KAPJKK9booA8kor1uigDySivW6KAPJKK9booA8kor1uvJKACvW68kr1ugAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigArySvW68koAK9brySrf8Aauof8/8Adf8Af5v8aAPUKK8v/tXUP+f+6/7/ADf40f2rqH/P/df9/m/xoA9Qory/+1dQ/wCf+6/7/N/jR/auof8AP/df9/m/xoA9Qory/wDtXUP+f+6/7/N/jR/auof8/wDdf9/m/wAaAPUKK8v/ALV1D/n/ALr/AL/N/jR/auof8/8Adf8Af5v8aAPUKK8v/tXUP+f+6/7/ADf40f2rqH/P/df9/m/xoA9Qory/+1dQ/wCf+6/7/N/jR/auof8AP/df9/m/xoA9Qory/wDtXUP+f+6/7/N/jR/auof8/wDdf9/m/wAaAPUKK8v/ALV1D/n/ALr/AL/N/jR/auof8/8Adf8Af5v8aAPUKK8v/tXUP+f+6/7/ADf40f2rqH/P/df9/m/xoA9Qory/+1dQ/wCf+6/7/N/jR/auof8AP/df9/m/xoA9Qory/wDtXUP+f+6/7/N/jR/auof8/wDdf9/m/wAaAPUKK8v/ALV1D/n/ALr/AL/N/jR/auof8/8Adf8Af5v8aAPUKK8v/tXUP+f+6/7/ADf40f2rqH/P/df9/m/xoA9Qory/+1dQ/wCf+6/7/N/jR/auof8AP/df9/m/xoA9Qory/wDtXUP+f+6/7/N/jR/auof8/wDdf9/m/wAaAPUKK8v/ALV1D/n/ALr/AL/N/jR/auof8/8Adf8Af5v8aAPUKK8v/tXUP+f+6/7/ADf40f2rqH/P/df9/m/xoA9Qory/+1dQ/wCf+6/7/N/jR/auof8AP/df9/m/xoA9QrySrf8Aauof8/8Adf8Af5v8aqUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQB//9k=",
    "width": 1280,
    "height": 800,
    "at": "2026-12-04T15:10:00Z",
    "input": {
      "supported": true,
      "via": "cdp_input",
      "scale": 1
    },
    "_note": "fixture frame is a 320x200 stand-in; real frames are up to 1280 wide, JPEG quality 60"
  },
  "stateExamples": {
    "connect_not_connected": {
      "id": "rs_grok02",
      "runtimeId": "grok-bot",
      "name": "Grok Bot",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_ok02",
      "state": "connect",
      "connect": {
        "reason": "not_connected",
        "message": "Connect your Grok Bot account to use it here.",
        "action": {
          "kind": "connect_account",
          "url": "allternit://connect/xai"
        },
        "launch": {
          "web": "https://grok.com/product/bot"
        }
      },
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "xai",
        "profileId": "xai-browser",
        "adapterId": "grok-bot",
        "accountBindingId": null,
        "vendorBotId": null,
        "threadId": null,
        "externalAgentId": null,
        "agentName": null,
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "app",
          "offscreen": true,
          "profile": null
        },
        "guarantee": "best_effort",
        "verified": null,
        "sources": []
      },
      "window": {
        "kind": "none",
        "available": false,
        "reason": "not_connected",
        "input": {
          "supported": false,
          "via": "none"
        }
      },
      "pause": null,
      "block": null,
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "connect_pick_agent": {
      "id": "rs_grok03",
      "runtimeId": "grok-bot",
      "name": "Grok Bot",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_ok03",
      "state": "connect",
      "connect": {
        "reason": "pick_agent",
        "message": "Your account has two bots. Pick one.",
        "action": {
          "kind": "pick_agent"
        },
        "choices": [
          {
            "externalAgentId": "grok-bot:Scout",
            "name": "Scout",
            "avatarUrl": null
          },
          {
            "externalAgentId": "grok-bot:Nova",
            "name": "Nova",
            "avatarUrl": null
          }
        ]
      },
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "xai",
        "profileId": "xai-browser",
        "adapterId": "grok-bot",
        "accountBindingId": "pab_grok01",
        "vendorBotId": null,
        "threadId": null,
        "externalAgentId": null,
        "agentName": null,
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "app",
          "offscreen": true,
          "profile": null
        },
        "guarantee": "best_effort",
        "verified": null,
        "sources": []
      },
      "window": {
        "kind": "cdp",
        "available": false,
        "reason": "pick_agent",
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": null,
      "block": null,
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "connect_app_not_running": {
      "id": "rs_grok04",
      "runtimeId": "grok-bot",
      "name": "Grok Bot",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_ok04",
      "state": "connect",
      "connect": {
        "reason": "app_not_running",
        "message": "Grok Bot is closed. Allternit needs to reopen it with a debug port, which quits it first.",
        "action": {
          "kind": "relaunch_app"
        },
        "launch": {
          "web": "https://grok.com/product/bot"
        }
      },
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "xai",
        "profileId": "xai-browser",
        "adapterId": "grok-bot",
        "accountBindingId": "pab_grok01",
        "vendorBotId": "bot_scout",
        "threadId": "thr_grok01",
        "externalAgentId": "grok-bot:Scout",
        "agentName": "Scout",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "app",
          "offscreen": true,
          "profile": null
        },
        "guarantee": "best_effort",
        "verified": null,
        "sources": [
          "lane",
          "mcp"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": false,
        "reason": "app_not_running",
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": null,
      "block": null,
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "connecting": {
      "id": "rs_grok05",
      "runtimeId": "grok-bot",
      "name": "Grok Bot",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_ok05",
      "state": "connecting",
      "connect": null,
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "xai",
        "profileId": "xai-browser",
        "adapterId": "grok-bot",
        "accountBindingId": "pab_grok01",
        "vendorBotId": "bot_scout",
        "threadId": "thr_grok01",
        "externalAgentId": "grok-bot:Scout",
        "agentName": "Scout",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "app",
          "offscreen": true,
          "profile": null
        },
        "guarantee": "best_effort",
        "verified": null,
        "sources": [
          "lane",
          "mcp"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": false,
        "reason": "connecting",
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": null,
      "block": null,
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "paused": {
      "id": "rs_grok06",
      "runtimeId": "grok-bot",
      "name": "Grok Bot",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_ok06",
      "state": "paused",
      "connect": null,
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop",
        "window"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "xai",
        "profileId": "xai-browser",
        "adapterId": "grok-bot",
        "accountBindingId": "pab_grok01",
        "vendorBotId": "bot_scout",
        "threadId": "thr_grok01",
        "externalAgentId": "grok-bot:Scout",
        "agentName": "Scout",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "app",
          "offscreen": true,
          "profile": null
        },
        "guarantee": "best_effort",
        "verified": null,
        "sources": [
          "lane",
          "mcp"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": true,
        "reason": null,
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": {
        "reason": "rate_limited",
        "retryAt": "2026-12-04T16:00:00Z"
      },
      "block": null,
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "blocked_adapter_drift": {
      "id": "rs_grok07",
      "runtimeId": "grok-bot",
      "name": "Grok Bot",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_ok07",
      "state": "blocked",
      "connect": null,
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "xai",
        "profileId": "xai-browser",
        "adapterId": "grok-bot",
        "accountBindingId": "pab_grok01",
        "vendorBotId": "bot_scout",
        "threadId": "thr_grok01",
        "externalAgentId": "grok-bot:Scout",
        "agentName": "Scout",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "app",
          "offscreen": true,
          "profile": null
        },
        "guarantee": "best_effort",
        "verified": null,
        "sources": [
          "lane",
          "mcp"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": false,
        "reason": "blocked",
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": null,
      "block": {
        "reason": "adapter_drift",
        "message": "Grok Bot changed and Allternit can no longer read it. One gap report was sent.",
        "action": {
          "kind": "open_app",
          "url": "https://grok.com/product/bot"
        }
      },
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "idle_fighter_avatar": {
      "id": "rs_grok08",
      "runtimeId": "grok-bot",
      "name": "Grok Bot",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_ok08",
      "state": "idle",
      "connect": null,
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop",
        "window"
      ],
      "avatar": {
        "choice": "fighter",
        "badge": true
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "xai",
        "profileId": "xai-browser",
        "adapterId": "grok-bot",
        "accountBindingId": "pab_grok01",
        "vendorBotId": "bot_scout",
        "threadId": "thr_grok01",
        "externalAgentId": "grok-bot:Scout",
        "agentName": "Scout",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "app",
          "offscreen": true,
          "profile": null
        },
        "guarantee": "best_effort",
        "verified": null,
        "sources": [
          "lane",
          "mcp"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": true,
        "reason": null,
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": null,
      "block": null,
      "seq": 9,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    }
  }
}
"""##
    static let claudeDuet = ##"""
{
  "_about": "Claude Duet via claude.ai/duet (Chrome profile lane, real window off screen). The approve variant mirrors Duet's 'Questions for you' card. Live check 12-04. Selectors: CONTRACT appendix A.",
  "session": {
    "id": "rs_duet01",
    "runtimeId": "claude-duet",
    "name": "Claude Duet",
    "host": {
      "sessionId": "ses_host_1",
      "kind": "chat"
    },
    "sessionId": "ses_child_et01",
    "state": "needs_approval",
    "connect": null,
    "driver": "gateway",
    "terminalId": null,
    "resumable": false,
    "resume": "none",
    "vendorSessionId": null,
    "look": "desktop",
    "looks": [
      "desktop",
      "window"
    ],
    "avatar": {
      "choice": "official",
      "badge": false
    },
    "banner": {
      "version": "",
      "model": "",
      "plan": "Your account",
      "cwd": "~"
    },
    "gateway": {
      "pack": "claude-duet",
      "profileId": "claude-duet-browser",
      "adapterId": "claude-duet-subscription",
      "accountBindingId": "pab_duet01",
      "vendorBotId": "bot_duet",
      "threadId": "thr_duet01",
      "externalAgentId": "claude-duet:main",
      "agentName": "Claude Duet",
      "host": {
        "kind": "this_device",
        "runtimeId": null,
        "online": true
      },
      "lane": {
        "browser": "chrome_profile",
        "offscreen": true,
        "profile": "claude-duet"
      },
      "guarantee": "best_effort",
      "verified": "2026-12-04",
      "sources": [
        "lane",
        "mcp"
      ]
    },
    "window": {
      "kind": "cdp",
      "available": true,
      "reason": null,
      "input": {
        "supported": true,
        "via": "cdp_input"
      }
    },
    "pause": null,
    "block": null,
    "seq": 9,
    "anchorSeq": 2,
    "createdAt": "2026-12-04T14:40:00Z",
    "lastActiveAt": "2026-12-04T15:10:00Z"
  },
  "runtime": {
    "id": "claude-duet",
    "name": "Claude Duet",
    "vendor": "Anthropic",
    "category": "personal",
    "tool": null,
    "more": false,
    "adapter": {
      "kind": "gateway"
    },
    "gateway": {
      "pack": "claude-duet",
      "agentNoun": "duet",
      "agents": "one",
      "consumesMcp": true,
      "mcp": {
        "setup": "claude_code_mcp_add",
        "status": "confirmed",
        "note": "Duet does not see claude.ai account connectors. Add Allternit to the Claude Code of the computer Duet works on: claude mcp add --transport http allternit-<bot> https://mcp.allternit.com/mcp/bots/<id> (live check 12-04)."
      },
      "profiles": [
        {
          "id": "claude-duet-browser",
          "adapterId": "claude-duet-subscription",
          "authType": "browser_session",
          "hosts": [
            "this_device",
            "cloud_computer"
          ],
          "browsers": [
            "chrome_profile",
            "safari"
          ],
          "window": "cdp",
          "windowSafari": "capture",
          "input": true,
          "guarantee": "best_effort",
          "verified": "2026-12-04"
        }
      ]
    },
    "connect": {
      "kind": "gateway",
      "launch": {
        "web": "https://claude.ai/duet"
      },
      "note": "Talks to Claude Duet through your own signed-in account. Open it in the vendor app any time."
    },
    "desktopApp": {
      "has": true,
      "name": "Claude Duet",
      "source": "https://claude.ai/duet",
      "checked": "2026-12-04"
    },
    "look": {
      "default": "desktop",
      "desktop": {
        "kind": "app",
        "bg": "#1c1c1e",
        "fg": "#ececec",
        "mu": "#8e8e93",
        "ac": "#d97757",
        "ac2": "#d97757",
        "radius": 12,
        "userStyle": "bubble",
        "input": "round",
        "light": {
          "bg": "#f5f5f6",
          "fg": "#1d1d1b",
          "mu": "#6e6e73",
          "ac": "#d97757",
          "ac2": "#d97757",
          "ok": "#1a7f37",
          "err": "#cf222e"
        },
        "skin": {
          "header": "stack",
          "newRule": true,
          "stamp": "Session",
          "stampTop": "",
          "stepStatus": "",
          "composerLeft": "+",
          "composerRight": [
            "mic"
          ],
          "send": "wave",
          "placeholder": "Message {name}",
          "id": "claude-duet"
        }
      },
      "avatar": {
        "default": "official",
        "options": [
          "official",
          "fighter",
          "Bot Mode look: Clawd",
          "Bot Mode look: Coda"
        ],
        "official": {
          "icon": "claude-duet"
        }
      },
      "sample": {
        "version": "1.0",
        "model": "Anthropic",
        "plan": "Your account",
        "cwd": "~"
      }
    },
    "words": {
      "status": {
        "idle": "Ready",
        "working": "Working",
        "needs_approval": "Needs your approval",
        "rate_limited": "Usage limit reached",
        "signed_out": "Sign in",
        "paused": "Paused",
        "blocked": "Needs you",
        "consent": "Not allowed yet",
        "app_open": "App is open"
      },
      "approval": {
        "title": "Needs your approval",
        "allow": "Allow once",
        "always": "Always allow",
        "deny": "Not now",
        "approve": "Approve"
      },
      "askFirst": "Ask first",
      "handoff": {
        "title": "Do this in Claude Duet",
        "open": "Open Claude Duet"
      },
      "tasks": {
        "progress": "In progress",
        "scheduled": "Scheduled",
        "done": "Completed"
      },
      "routine": "Routine"
    },
    "approvalStyle": "approve",
    "installCommand": null
  },
  "events": {
    "seq": 9,
    "state": "needs_approval",
    "driver": "gateway",
    "terminalId": null,
    "items": [
      {
        "seq": 1,
        "kind": "user",
        "text": "What do I need to know before 10am?"
      },
      {
        "seq": 2,
        "kind": "step",
        "tool": "Read",
        "arg": "calendar",
        "result": "3 meetings",
        "status": "done",
        "source": "lane"
      },
      {
        "seq": 3,
        "kind": "step",
        "tool": "Read",
        "arg": "inbox",
        "result": "2 need a reply",
        "status": "done",
        "source": "lane"
      },
      {
        "seq": 4,
        "kind": "text",
        "id": "gw-u1",
        "text": "Morning brief: standup at 9:30 moved to 9:45, Priya is waiting on the pricing numbers, and your 2pm overlaps with the dentist.",
        "final": true,
        "source": "lane",
        "guarantee": "best_effort",
        "untrusted": true,
        "via": null
      },
      {
        "seq": 5,
        "kind": "task",
        "taskId": "tk_u1",
        "title": "Morning brief",
        "status": "scheduled",
        "when": null,
        "progress": null,
        "routine": true,
        "schedule": "Every day 7:30",
        "needs_approval": false
      },
      {
        "seq": 6,
        "kind": "step",
        "tool": "Running a command",
        "arg": "claude mcp add allternit-duet",
        "result": "",
        "status": "running",
        "source": "lane"
      },
      {
        "seq": 7,
        "kind": "step",
        "tool": "list_tasks",
        "arg": "Allternit board",
        "result": "2 tasks released to bots",
        "status": "done",
        "source": "mcp"
      },
      {
        "seq": 8,
        "kind": "approval",
        "approvalId": "ap_u1",
        "authority": "vendor",
        "variant": "approve",
        "title": "Needs your approval",
        "detail": "Attachment: pricing-q1.xlsx, 48 KB",
        "what": "Send Priya the pricing sheet",
        "options": [
          {
            "id": "approve",
            "label": "Approve",
            "kind": "approve"
          },
          {
            "id": "deny",
            "label": "Not now",
            "kind": "deny"
          }
        ],
        "action": null,
        "status": "pending",
        "by": null,
        "source": "lane",
        "guarantee": "best_effort",
        "untrusted": true
      },
      {
        "seq": 9,
        "kind": "approval",
        "approvalId": "ap_u2",
        "authority": "vendor",
        "variant": "approve",
        "title": "Questions for you",
        "detail": "Duet saw 41 GB in cache folders.",
        "what": "Question 1 of 3: which folders may I clear?",
        "options": [
          {
            "id": "opt_1",
            "label": "Clear the cache folders",
            "kind": "approve"
          },
          {
            "id": "opt_2",
            "label": "Clear everything older than 30 days",
            "kind": "approve"
          },
          {
            "id": "deny",
            "label": "Not now",
            "kind": "deny"
          }
        ],
        "action": null,
        "status": "pending",
        "by": null,
        "source": "lane",
        "guarantee": "best_effort",
        "untrusted": true
      }
    ],
    "screen": null,
    "connect": null,
    "pause": null,
    "block": null,
    "window": {
      "available": true,
      "rev": 31
    }
  },
  "window": {
    "rev": 31,
    "mime": "image/jpeg",
    "data": "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDABQODxIPDRQSEBIXFRQYHjIhHhwcHj0sLiQySUBMS0dARkVQWnNiUFVtVkVGZIhlbXd7gYKBTmCNl4x9lnN+gXz/2wBDARUXFx4aHjshITt8U0ZTfHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHz/wAARCADIAUADASIAAhEBAxEB/8QAHwAAAQUBAQEBAQEAAAAAAAAAAAECAwQFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1FhByJxFDKBkaEII0KxwRVS0fAkM2JyggkKFhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/8QAHwEAAwEBAQEBAQEBAQAAAAAAAAECAwQFBgcICQoL/8QAtREAAgECBAQDBAcFBAQAAQJ3AAECAxEEBSExBhJBUQdhcRMiMoEIFEKRobHBCSMzUvAVYnLRChYkNOEl8RcYGRomJygpKjU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6goOEhYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4uPk5ebn6Onq8vP09fb3+Pn6/9oADAMBAAIRAxEAPwDr6KKkoAjoqSigCOipKKAI6KkooAjoqSigCOipKKAI6KkooAjoqSigCOipKKAI6KkooAjoqSigCOipKKAI6KkooAjoqSigCOipKKAI6KkooAjoqSigCOipKKAI6KkooAjoqSo6ACpKjqSgAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAqOpKjoAKkqOjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKjoyfWigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKAP/Z",
    "width": 1280,
    "height": 800,
    "at": "2026-12-04T15:10:00Z",
    "input": {
      "supported": true,
      "via": "cdp_input",
      "scale": 1
    },
    "_note": "fixture frame is a 320x200 stand-in; real frames are up to 1280 wide, JPEG quality 60"
  },
  "stateExamples": {
    "live": {
      "id": "rs_duet02",
      "runtimeId": "claude-duet",
      "name": "Claude Duet",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_et02",
      "state": "live",
      "connect": null,
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop",
        "window"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "claude-duet",
        "profileId": "claude-duet-browser",
        "adapterId": "claude-duet-subscription",
        "accountBindingId": "pab_duet01",
        "vendorBotId": "bot_duet",
        "threadId": "thr_duet01",
        "externalAgentId": "claude-duet:main",
        "agentName": "Claude Duet",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "chrome_profile",
          "offscreen": true,
          "profile": "claude-duet"
        },
        "guarantee": "best_effort",
        "verified": "2026-12-04",
        "sources": [
          "lane",
          "mcp"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": true,
        "reason": null,
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": null,
      "block": null,
      "seq": 4,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "blocked_lane_blocked": {
      "id": "rs_duet03",
      "runtimeId": "claude-duet",
      "name": "Claude Duet",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_et03",
      "state": "blocked",
      "connect": null,
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "claude-duet",
        "profileId": "claude-duet-browser",
        "adapterId": "claude-duet-subscription",
        "accountBindingId": "pab_duet01",
        "vendorBotId": "bot_duet",
        "threadId": "thr_duet01",
        "externalAgentId": "claude-duet:main",
        "agentName": "Claude Duet",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "chrome_profile",
          "offscreen": true,
          "profile": "claude-duet"
        },
        "guarantee": "best_effort",
        "verified": "2026-12-04",
        "sources": [
          "lane",
          "mcp"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": false,
        "reason": "blocked",
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": null,
      "block": {
        "reason": "lane_blocked",
        "message": "claude.ai is asking for a check (Cloudflare). Allternit does not solve it. Open Claude to finish it.",
        "action": {
          "kind": "launch",
          "url": "https://claude.ai/duet"
        }
      },
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "blocked_vendor_unavailable": {
      "id": "rs_duet04",
      "runtimeId": "claude-duet",
      "name": "Claude Duet",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_et04",
      "state": "blocked",
      "connect": null,
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "claude-duet",
        "profileId": "claude-duet-browser",
        "adapterId": "claude-duet-subscription",
        "accountBindingId": "pab_duet01",
        "vendorBotId": "bot_duet",
        "threadId": "thr_duet01",
        "externalAgentId": "claude-duet:main",
        "agentName": "Claude Duet",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "chrome_profile",
          "offscreen": true,
          "profile": "claude-duet"
        },
        "guarantee": "best_effort",
        "verified": "2026-12-04",
        "sources": [
          "lane",
          "mcp"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": false,
        "reason": "blocked",
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": null,
      "block": {
        "reason": "vendor_unavailable",
        "message": "Duet is not available on this account (US preview).",
        "action": {
          "kind": "launch",
          "url": "https://claude.com/product/claude-duet"
        }
      },
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "connect_not_signed_in": {
      "id": "rs_duet05",
      "runtimeId": "claude-duet",
      "name": "Claude Duet",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_et05",
      "state": "connect",
      "connect": {
        "reason": "not_signed_in",
        "message": "Sign in to claude.ai in the Allternit browser window.",
        "action": {
          "kind": "sign_in"
        },
        "launch": {
          "web": "https://claude.ai/duet"
        }
      },
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "claude-duet",
        "profileId": "claude-duet-browser",
        "adapterId": "claude-duet-subscription",
        "accountBindingId": "pab_duet01",
        "vendorBotId": "bot_duet",
        "threadId": "thr_duet01",
        "externalAgentId": "claude-duet:main",
        "agentName": "Claude Duet",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "chrome_profile",
          "offscreen": true,
          "profile": "claude-duet"
        },
        "guarantee": "best_effort",
        "verified": "2026-12-04",
        "sources": [
          "lane",
          "mcp"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": false,
        "reason": "not_signed_in",
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": null,
      "block": null,
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "blocked_refused": {
      "id": "rs_duet06",
      "runtimeId": "claude-duet",
      "name": "Claude Duet",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_et06",
      "state": "blocked",
      "connect": null,
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "claude-duet",
        "profileId": "claude-duet-browser",
        "adapterId": "claude-duet-subscription",
        "accountBindingId": "pab_duet01",
        "vendorBotId": "bot_duet",
        "threadId": "thr_duet01",
        "externalAgentId": "claude-duet:main",
        "agentName": "Claude Duet",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "chrome_profile",
          "offscreen": true,
          "profile": "claude-duet"
        },
        "guarantee": "best_effort",
        "verified": "2026-12-04",
        "sources": [
          "lane",
          "mcp"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": false,
        "reason": "blocked",
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": null,
      "block": {
        "reason": "refused",
        "message": "Allternit's policy refused this request.",
        "action": {
          "kind": "none",
          "url": null
        }
      },
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    }
  }
}
"""##
    static let chatgptDots = ##"""
{
  "_about": "dots (OpenAI), runtime id `dots`, skin id `chatgpt-dots`. Eoj's account is in Safari, so the primary session uses the Safari lane (window capture). Selectors: CONTRACT appendix A.",
  "session": {
    "id": "rs_dots01",
    "runtimeId": "dots",
    "name": "dots",
    "host": {
      "sessionId": "ses_host_1",
      "kind": "chat"
    },
    "sessionId": "ses_child_ts01",
    "state": "needs_approval",
    "connect": null,
    "driver": "gateway",
    "terminalId": null,
    "resumable": false,
    "resume": "none",
    "vendorSessionId": null,
    "look": "desktop",
    "looks": [
      "desktop",
      "window"
    ],
    "avatar": {
      "choice": "official",
      "badge": false
    },
    "banner": {
      "version": "",
      "model": "",
      "plan": "Your account",
      "cwd": "~"
    },
    "gateway": {
      "pack": "openai",
      "profileId": "openai-browser",
      "adapterId": "chatgpt-dots",
      "accountBindingId": "pab_dots01",
      "vendorBotId": "bot_dot",
      "threadId": "thr_dots01",
      "externalAgentId": "chatgpt-dots:dot",
      "agentName": "Dot",
      "host": {
        "kind": "this_device",
        "runtimeId": null,
        "online": true
      },
      "lane": {
        "browser": "safari",
        "offscreen": true,
        "profile": null
      },
      "guarantee": "best_effort",
      "verified": "2026-12-04",
      "sources": [
        "lane"
      ]
    },
    "window": {
      "kind": "capture",
      "available": true,
      "reason": null,
      "input": {
        "supported": true,
        "via": "apple_events",
        "best_effort": true
      }
    },
    "pause": null,
    "block": null,
    "seq": 8,
    "anchorSeq": 2,
    "createdAt": "2026-12-04T14:40:00Z",
    "lastActiveAt": "2026-12-04T15:10:00Z"
  },
  "runtime": {
    "id": "dots",
    "name": "dots",
    "vendor": "OpenAI",
    "category": "personal",
    "tool": null,
    "more": false,
    "adapter": {
      "kind": "gateway"
    },
    "gateway": {
      "pack": "openai",
      "agentNoun": "dot",
      "agents": "many",
      "consumesMcp": "unverified",
      "mcp": {
        "setup": "developer_mode",
        "status": "unverified",
        "note": "A dot sees ChatGPT's built-in apps. A custom connector is unconfirmed (live gate 12-04)."
      },
      "profiles": [
        {
          "id": "openai-browser",
          "adapterId": "chatgpt-dots",
          "authType": "browser_session",
          "hosts": [
            "this_device",
            "cloud_computer"
          ],
          "browsers": [
            "chrome_profile",
            "safari"
          ],
          "window": "cdp",
          "windowSafari": "capture",
          "input": true,
          "guarantee": "best_effort",
          "verified": "2026-12-04"
        }
      ]
    },
    "connect": {
      "kind": "gateway",
      "launch": {
        "web": "https://chatgpt.com/dots"
      },
      "note": "Talks to dots through your own signed-in account. Open it in the vendor app any time."
    },
    "desktopApp": {
      "has": true,
      "name": "dots",
      "source": "https://chatgpt.com/dots",
      "checked": "2026-12-04"
    },
    "look": {
      "default": "desktop",
      "desktop": {
        "kind": "app",
        "bg": "#1c1c1e",
        "fg": "#ececec",
        "mu": "#8e8e93",
        "ac": "#10a37f",
        "ac2": "#10a37f",
        "radius": 12,
        "userStyle": "bubble",
        "input": "round",
        "light": {
          "bg": "#f4f4f4",
          "fg": "#1d1d1b",
          "mu": "#6e6e73",
          "ac": "#0d0d0d",
          "ac2": "#0d0d0d",
          "ok": "#1a7f37",
          "err": "#cf222e"
        },
        "skin": {
          "header": "stack",
          "composerLeft": "+",
          "composerRight": [
            "mic"
          ],
          "send": "↑",
          "placeholder": "Send a message",
          "vars": {
            "--dot": "#b8d648",
            "--dot-fg": "#1a1a1a",
            "--ac": "#6f8a14",
            "--ac2": "#6f8a14"
          },
          "id": "chatgpt-dots"
        }
      },
      "avatar": {
        "default": "official",
        "options": [
          "official",
          "fighter",
          "Bot Mode look: Dot"
        ],
        "official": {
          "icon": "chatgpt-dots"
        }
      },
      "sample": {
        "version": "1.0",
        "model": "OpenAI",
        "plan": "Your account",
        "cwd": "~"
      }
    },
    "words": {
      "status": {
        "idle": "Ready",
        "working": "Working",
        "needs_approval": "Ask first",
        "rate_limited": "Usage limit reached",
        "signed_out": "Log in",
        "paused": "Paused",
        "blocked": "Needs you",
        "consent": "Not allowed yet",
        "app_open": "App is open",
        "hand_off": "Hand off"
      },
      "approval": {
        "title": "Ask first",
        "allow": "Allow once",
        "always": "Always allow",
        "deny": "Deny",
        "approve": "Approve"
      },
      "askFirst": "Ask first",
      "handoff": {
        "title": "Do this in dots",
        "open": "Open dots"
      },
      "tasks": {
        "progress": "In progress",
        "scheduled": "Scheduled",
        "done": "Completed"
      },
      "routine": "Routine"
    },
    "approvalStyle": "askfirst",
    "installCommand": null
  },
  "events": {
    "seq": 8,
    "state": "needs_approval",
    "driver": "gateway",
    "terminalId": null,
    "items": [
      {
        "seq": 1,
        "kind": "user",
        "text": "Book dinner for 4 on Friday near the office."
      },
      {
        "seq": 2,
        "kind": "step",
        "tool": "Search",
        "arg": "tables near 55401",
        "result": "6 places",
        "status": "done",
        "source": "lane"
      },
      {
        "seq": 3,
        "kind": "step",
        "tool": "Check",
        "arg": "calendar",
        "result": "Fri 7:30 pm free",
        "status": "done",
        "source": "lane"
      },
      {
        "seq": 4,
        "kind": "text",
        "id": "gw-d1",
        "text": "Spoon & Stable has a table for 4 at 7:30 pm. It is 6 minutes from the office.",
        "final": true,
        "source": "lane",
        "guarantee": "best_effort",
        "untrusted": true,
        "via": null
      },
      {
        "seq": 5,
        "kind": "task",
        "taskId": "tk_d1",
        "title": "Confirm the table by email",
        "status": "scheduled",
        "when": "Thu 9:00",
        "progress": null,
        "routine": false,
        "schedule": null,
        "needs_approval": false
      },
      {
        "seq": 6,
        "kind": "approval",
        "approvalId": "ap_d1",
        "authority": "vendor",
        "variant": "askfirst",
        "title": "Ask first",
        "detail": "Uses your saved card as the hold. No charge today.",
        "what": "Reserve Spoon & Stable, Fri 7:30 pm, 4 guests",
        "options": [
          {
            "id": "allow_once",
            "label": "Allow once",
            "kind": "approve"
          },
          {
            "id": "allow_always",
            "label": "Always allow",
            "kind": "approve_always"
          },
          {
            "id": "deny",
            "label": "Deny",
            "kind": "deny"
          }
        ],
        "action": null,
        "status": "approved",
        "by": "you",
        "source": "lane",
        "guarantee": "best_effort",
        "untrusted": true
      },
      {
        "seq": 7,
        "kind": "notice",
        "level": "info",
        "code": "lane_fallback",
        "text": "Safari lane: reading the reply from the page. Add Allternit to your dot for structured steps.",
        "retryAt": null,
        "action": null
      },
      {
        "seq": 8,
        "kind": "approval",
        "approvalId": "ap_d2",
        "authority": "vendor",
        "variant": "handoff",
        "title": "Do this in dots",
        "detail": "A payment step needs you in the dots app.",
        "what": "Add your card to finish the booking",
        "options": [],
        "action": {
          "kind": "open_app",
          "label": "Open dots",
          "url": "https://chatgpt.com/dots"
        },
        "status": "pending",
        "by": null,
        "source": "lane",
        "guarantee": "best_effort",
        "untrusted": true
      }
    ],
    "screen": null,
    "connect": null,
    "pause": null,
    "block": null,
    "window": {
      "available": true,
      "rev": 9
    }
  },
  "window": {
    "rev": 9,
    "mime": "image/jpeg",
    "data": "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDABQODxIPDRQSEBIXFRQYHjIhHhwcHj0sLiQySUBMS0dARkVQWnNiUFVtVkVGZIhlbXd7gYKBTmCNl4x9lnN+gXz/2wBDARUXFx4aHjshITt8U0ZTfHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHz/wAARCADIAUADASIAAhEBAxEB/8QAHwAAAQUBAQEBAQEAAAAAAAAAAAECAwQFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1FhByJxFDKBkaEII0KxwRVS0fAkM2JyggkKFhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/8QAHwEAAwEBAQEBAQEBAQAAAAAAAAECAwQFBgcICQoL/8QAtREAAgECBAQDBAcFBAQAAQJ3AAECAxEEBSExBhJBUQdhcRMiMoEIFEKRobHBCSMzUvAVYnLRChYkNOEl8RcYGRomJygpKjU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6goOEhYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4uPk5ebn6Onq8vP09fb3+Pn6/9oADAMBAAIRAxEAPwDlKKK9eoA8hor16igDyGivXqKAPIaK9eooA8hor16igDyGivXqKAPIaK9eooA8hor16igDyGivXqKAPIaK9eooA8hor16igDyGivXqKAPIaK9eooA8hor16igDyGivXqKAPIaK9eooA8hor16igDyGivXqKAPIaK9eooA8hor16vIaACvXq8hr16gAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAryGvXq8hoAK9eryGrn9raj/z/wB1/wB/m/xoA9Sory3+1tR/5/7r/v8AN/jR/a2o/wDP/df9/m/xoA9Sory3+1tR/wCf+6/7/N/jR/a2o/8AP/df9/m/xoA9Sory3+1tR/5/7r/v83+NH9raj/z/AN1/3+b/ABoA9Sory3+1tR/5/wC6/wC/zf40f2tqP/P/AHX/AH+b/GgD1KivLf7W1H/n/uv+/wA3+NH9raj/AM/91/3+b/GgD1KivLf7W1H/AJ/7r/v83+NH9raj/wA/91/3+b/GgD1KivLf7W1H/n/uv+/zf40f2tqP/P8A3X/f5v8AGgD1KivLf7W1H/n/ALr/AL/N/jR/a2o/8/8Adf8Af5v8aAPUqK8t/tbUf+f+6/7/ADf40f2tqP8Az/3X/f5v8aAPUqK8t/tbUf8An/uv+/zf40f2tqP/AD/3X/f5v8aAPUqK8t/tbUf+f+6/7/N/jR/a2o/8/wDdf9/m/wAaAPUqK8t/tbUf+f8Auv8Av83+NH9raj/z/wB1/wB/m/xoA9Sory3+1tR/5/7r/v8AN/jR/a2o/wDP/df9/m/xoA9Sory3+1tR/wCf+6/7/N/jR/a2o/8AP/df9/m/xoA9Sory3+1tR/5/7r/v83+NH9raj/z/AN1/3+b/ABoA9Sory3+1tR/5/wC6/wC/zf40f2tqP/P/AHX/AH+b/GgD1KivLf7W1H/n/uv+/wA3+NH9raj/AM/91/3+b/GgD1KivLf7W1H/AJ/7r/v83+NH9raj/wA/91/3+b/GgD1KvIauf2tqP/P/AHX/AH+b/GqdABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAFFFFABRRRQAUUUUAf//Z",
    "width": 1280,
    "height": 800,
    "at": "2026-12-04T15:10:00Z",
    "input": {
      "supported": true,
      "via": "apple_events",
      "scale": 1
    },
    "_note": "fixture frame is a 320x200 stand-in; real frames are up to 1280 wide, JPEG quality 60"
  },
  "stateExamples": {
    "connect_not_signed_in": {
      "id": "rs_dots02",
      "runtimeId": "dots",
      "name": "dots",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_ts02",
      "state": "connect",
      "connect": {
        "reason": "not_signed_in",
        "message": "Sign in to ChatGPT in Safari to use your dot.",
        "action": {
          "kind": "sign_in"
        },
        "launch": {
          "web": "https://chatgpt.com/dots"
        }
      },
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "openai",
        "profileId": "openai-browser",
        "adapterId": "chatgpt-dots",
        "accountBindingId": "pab_dots01",
        "vendorBotId": "bot_dot",
        "threadId": "thr_dots01",
        "externalAgentId": "chatgpt-dots:dot",
        "agentName": "Dot",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "safari",
          "offscreen": true,
          "profile": null
        },
        "guarantee": "best_effort",
        "verified": "2026-12-04",
        "sources": [
          "lane"
        ]
      },
      "window": {
        "kind": "capture",
        "available": false,
        "reason": "not_signed_in",
        "input": {
          "supported": true,
          "via": "apple_events"
        }
      },
      "pause": null,
      "block": null,
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "connect_no_plan": {
      "id": "rs_dots03",
      "runtimeId": "dots",
      "name": "dots",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_ts03",
      "state": "connect",
      "connect": {
        "reason": "no_plan",
        "message": "dots is not on this ChatGPT plan yet.",
        "action": {
          "kind": "none",
          "url": "https://openai.com/index/introducing-dots/"
        }
      },
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "openai",
        "profileId": "openai-browser",
        "adapterId": "chatgpt-dots",
        "accountBindingId": "pab_dots01",
        "vendorBotId": "bot_dot",
        "threadId": "thr_dots01",
        "externalAgentId": "chatgpt-dots:dot",
        "agentName": "Dot",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "safari",
          "offscreen": true,
          "profile": null
        },
        "guarantee": "best_effort",
        "verified": "2026-12-04",
        "sources": [
          "lane"
        ]
      },
      "window": {
        "kind": "none",
        "available": false,
        "reason": "no_plan",
        "input": {
          "supported": false,
          "via": "none"
        }
      },
      "pause": null,
      "block": null,
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "live_chrome_profile_lane": {
      "id": "rs_dots04",
      "runtimeId": "dots",
      "name": "dots",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_ts04",
      "state": "live",
      "connect": null,
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop",
        "window"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "openai",
        "profileId": "openai-browser",
        "adapterId": "chatgpt-dots",
        "accountBindingId": "pab_dots01",
        "vendorBotId": "bot_dot",
        "threadId": "thr_dots01",
        "externalAgentId": "chatgpt-dots:dot",
        "agentName": "Dot",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "chrome_profile",
          "offscreen": true,
          "profile": "chatgpt-dots"
        },
        "guarantee": "best_effort",
        "verified": "2026-12-04",
        "sources": [
          "lane"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": true,
        "reason": null,
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": null,
      "block": null,
      "seq": 5,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "blocked_lane_blocked": {
      "id": "rs_dots05",
      "runtimeId": "dots",
      "name": "dots",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_ts05",
      "state": "blocked",
      "connect": null,
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "openai",
        "profileId": "openai-browser",
        "adapterId": "chatgpt-dots",
        "accountBindingId": "pab_dots01",
        "vendorBotId": "bot_dot",
        "threadId": "thr_dots01",
        "externalAgentId": "chatgpt-dots:dot",
        "agentName": "Dot",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "safari",
          "offscreen": true,
          "profile": null
        },
        "guarantee": "best_effort",
        "verified": "2026-12-04",
        "sources": [
          "lane"
        ]
      },
      "window": {
        "kind": "capture",
        "available": false,
        "reason": "blocked",
        "input": {
          "supported": true,
          "via": "apple_events"
        }
      },
      "pause": null,
      "block": {
        "reason": "lane_blocked",
        "message": "ChatGPT asked for a check. Finish it in the browser, then try again.",
        "action": {
          "kind": "launch",
          "url": "https://chatgpt.com/dots"
        }
      },
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "host_offline_cloud": {
      "id": "rs_dots06",
      "runtimeId": "dots",
      "name": "dots",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_ts06",
      "state": "connect",
      "connect": {
        "reason": "host_offline",
        "message": "Your cloud computer is offline.",
        "action": {
          "kind": "connect_computer"
        }
      },
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "openai",
        "profileId": "openai-browser",
        "adapterId": "chatgpt-dots",
        "accountBindingId": "pab_dots01",
        "vendorBotId": "bot_dot",
        "threadId": "thr_dots01",
        "externalAgentId": "chatgpt-dots:dot",
        "agentName": "Dot",
        "host": {
          "kind": "cloud_computer",
          "runtimeId": null,
          "online": false
        },
        "lane": {
          "browser": "chrome_profile",
          "offscreen": true,
          "profile": null
        },
        "guarantee": "best_effort",
        "verified": "2026-12-04",
        "sources": [
          "lane"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": false,
        "reason": "host_offline",
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": null,
      "block": null,
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    }
  }
}
"""##
    static let metaMuse = ##"""
{
  "_about": "Muse (Meta), runtime id `muse`, skin id `meta-muse`. NOT CHECKED LIVE (no account): every selector, the entry URL and the WhatsApp fallback are inferred; guarantee best_effort; verified null.",
  "session": {
    "id": "rs_muse01",
    "runtimeId": "muse",
    "name": "Muse",
    "host": {
      "sessionId": "ses_host_1",
      "kind": "chat"
    },
    "sessionId": "ses_child_se01",
    "state": "needs_approval",
    "connect": null,
    "driver": "gateway",
    "terminalId": null,
    "resumable": false,
    "resume": "none",
    "vendorSessionId": null,
    "look": "desktop",
    "looks": [
      "desktop",
      "window"
    ],
    "avatar": {
      "choice": "official",
      "badge": false
    },
    "banner": {
      "version": "",
      "model": "",
      "plan": "Your account",
      "cwd": "~"
    },
    "gateway": {
      "pack": "meta",
      "profileId": "meta-web",
      "adapterId": "meta-muse-web",
      "accountBindingId": "pab_muse01",
      "vendorBotId": "bot_muse",
      "threadId": "thr_muse01",
      "externalAgentId": "meta-muse:main",
      "agentName": "Muse",
      "host": {
        "kind": "this_device",
        "runtimeId": null,
        "online": true
      },
      "lane": {
        "browser": "chrome_profile",
        "offscreen": true,
        "profile": "meta-muse-web"
      },
      "guarantee": "best_effort",
      "verified": null,
      "sources": [
        "lane",
        "channel"
      ]
    },
    "window": {
      "kind": "cdp",
      "available": true,
      "reason": null,
      "input": {
        "supported": true,
        "via": "cdp_input"
      }
    },
    "pause": null,
    "block": null,
    "seq": 9,
    "anchorSeq": 2,
    "createdAt": "2026-12-04T14:40:00Z",
    "lastActiveAt": "2026-12-04T15:10:00Z"
  },
  "runtime": {
    "id": "muse",
    "name": "Muse",
    "vendor": "Meta",
    "category": "personal",
    "tool": null,
    "more": false,
    "adapter": {
      "kind": "gateway"
    },
    "gateway": {
      "pack": "meta",
      "agentNoun": "agent",
      "agents": "one",
      "consumesMcp": "unverified",
      "mcp": {
        "setup": "none",
        "status": "unverified",
        "note": "G-Muse-2: does Muse accept a remote MCP connector. Not checked: Eoj has no Muse account."
      },
      "profiles": [
        {
          "id": "meta-web",
          "adapterId": "meta-muse-web",
          "authType": "browser_session",
          "hosts": [
            "this_device",
            "cloud_computer"
          ],
          "browsers": [
            "chrome_profile",
            "safari"
          ],
          "window": "cdp",
          "windowSafari": "capture",
          "input": true,
          "guarantee": "best_effort",
          "verified": null
        }
      ]
    },
    "connect": {
      "kind": "gateway",
      "launch": {
        "web": "https://ai.meta.com/muse/"
      },
      "note": "Talks to Muse through your own signed-in account. Open it in the vendor app any time."
    },
    "desktopApp": {
      "has": true,
      "name": "Muse",
      "source": "https://ai.meta.com/muse/",
      "checked": "2026-12-04"
    },
    "look": {
      "default": "desktop",
      "desktop": {
        "kind": "app",
        "bg": "#1c1c1e",
        "fg": "#ececec",
        "mu": "#8e8e93",
        "ac": "#0064e1",
        "ac2": "#0064e1",
        "radius": 12,
        "userStyle": "bubble",
        "input": "round",
        "light": {
          "bg": "#f5f5f6",
          "fg": "#1d1d1b",
          "mu": "#6e6e73",
          "ac": "#0064e1",
          "ac2": "#0064e1",
          "ok": "#1a7f37",
          "err": "#cf222e"
        },
        "skin": {
          "header": "stack",
          "newRule": true,
          "stamp": "",
          "stampTop": "",
          "stepStatus": "Done",
          "composerLeft": "+",
          "composerRight": [
            "mic"
          ],
          "send": "↑",
          "placeholder": "Message",
          "id": "meta-muse"
        }
      },
      "avatar": {
        "default": "official",
        "options": [
          "official",
          "fighter"
        ],
        "official": {
          "icon": "meta-muse"
        }
      },
      "sample": {
        "version": "1.0",
        "model": "Meta",
        "plan": "Your account",
        "cwd": "~"
      }
    },
    "words": {
      "status": {
        "idle": "Ready",
        "working": "Working",
        "needs_approval": "Needs your approval",
        "rate_limited": "Usage limit reached",
        "signed_out": "Sign in",
        "paused": "Paused",
        "blocked": "Needs you",
        "consent": "Not allowed yet",
        "app_open": "App is open"
      },
      "approval": {
        "title": "Needs your approval",
        "allow": "Allow once",
        "always": "Always allow",
        "deny": "Deny",
        "approve": "Allow"
      },
      "askFirst": "Ask first",
      "handoff": {
        "title": "Do this in Muse",
        "open": "Open Muse"
      },
      "tasks": {
        "progress": "In progress",
        "scheduled": "Scheduled",
        "done": "Completed"
      },
      "routine": "Routine"
    },
    "approvalStyle": "approve",
    "installCommand": null
  },
  "events": {
    "seq": 9,
    "state": "needs_approval",
    "driver": "gateway",
    "terminalId": null,
    "items": [
      {
        "seq": 1,
        "kind": "user",
        "text": "Plan a long weekend in Lisbon and tell Sam on WhatsApp."
      },
      {
        "seq": 2,
        "kind": "step",
        "tool": "Search",
        "arg": "flights MSP to LIS",
        "result": "3 options",
        "status": "done",
        "source": "lane"
      },
      {
        "seq": 3,
        "kind": "step",
        "tool": "Read",
        "arg": "calendar",
        "result": "Feb 13 to 16 free",
        "status": "done",
        "source": "lane"
      },
      {
        "seq": 4,
        "kind": "text",
        "id": "gw-m1",
        "text": "Draft plan: fly Fri Feb 13, hotel in Alfama, Sintra on Saturday. I messaged Sam on WhatsApp and I am waiting for a reply.",
        "final": true,
        "source": "lane",
        "guarantee": "best_effort",
        "untrusted": true,
        "via": null
      },
      {
        "seq": 5,
        "kind": "note",
        "text": "Sent over WhatsApp."
      },
      {
        "seq": 6,
        "kind": "text",
        "id": "ch-m1",
        "text": "Sam: Lisbon sounds great, I am in.",
        "final": true,
        "source": "channel",
        "guarantee": "inferred",
        "untrusted": true,
        "via": null
      },
      {
        "seq": 7,
        "kind": "task",
        "taskId": "tk_m1",
        "title": "Waiting for Sam on WhatsApp",
        "status": "progress",
        "when": "Sent 9:12",
        "progress": null,
        "routine": false,
        "schedule": null,
        "needs_approval": false
      },
      {
        "seq": 8,
        "kind": "notice",
        "level": "warn",
        "code": "lane_fallback",
        "text": "The browser lane is signed out. Replies come over WhatsApp until you sign in.",
        "retryAt": null,
        "action": null
      },
      {
        "seq": 9,
        "kind": "approval",
        "approvalId": "ap_m1",
        "authority": "vendor",
        "variant": "approve",
        "title": "Needs your approval",
        "detail": "Free cancellation until Feb 10",
        "what": "Book Hotel Alfama, 3 nights, $412",
        "options": [
          {
            "id": "approve",
            "label": "Allow",
            "kind": "approve"
          },
          {
            "id": "deny",
            "label": "Deny",
            "kind": "deny"
          }
        ],
        "action": null,
        "status": "pending",
        "by": null,
        "source": "lane",
        "guarantee": "inferred",
        "untrusted": true
      }
    ],
    "screen": null,
    "connect": null,
    "pause": null,
    "block": null,
    "window": {
      "available": true,
      "rev": null
    }
  },
  "window": {
    "rev": 1,
    "mime": "image/jpeg",
    "data": "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDABQODxIPDRQSEBIXFRQYHjIhHhwcHj0sLiQySUBMS0dARkVQWnNiUFVtVkVGZIhlbXd7gYKBTmCNl4x9lnN+gXz/2wBDARUXFx4aHjshITt8U0ZTfHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHz/wAARCADIAUADASIAAhEBAxEB/8QAHwAAAQUBAQEBAQEAAAAAAAAAAAECAwQFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1FhByJxFDKBkaEII0KxwRVS0fAkM2JyggkKFhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/8QAHwEAAwEBAQEBAQEBAQAAAAAAAAECAwQFBgcICQoL/8QAtREAAgECBAQDBAcFBAQAAQJ3AAECAxEEBSExBhJBUQdhcRMiMoEIFEKRobHBCSMzUvAVYnLRChYkNOEl8RcYGRomJygpKjU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6goOEhYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4uPk5ebn6Onq8vP09fb3+Pn6/9oADAMBAAIRAxEAPwDr6KKkoAjoqSigCOipKKAI6KkooAjoqSigCOipKKAI6KkooAjoqSigCOipKKAI6KkooAjoqSigCOipKKAI6KkooAjoqSigCOipKKAI6KkooAjoqSigCOipKKAI6KkooAjoqSo6ACpKjqSgAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAqOpKjoAKkqOjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKKjyfWjJ9aAJKjoyfWigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKAP/Z",
    "width": 1280,
    "height": 800,
    "at": "2026-12-04T15:10:00Z",
    "input": {
      "supported": true,
      "via": "cdp_input",
      "scale": 1
    },
    "_note": "fixture frame is a 320x200 stand-in; real frames are up to 1280 wide, JPEG quality 60"
  },
  "stateExamples": {
    "connect_no_plan": {
      "id": "rs_muse02",
      "runtimeId": "muse",
      "name": "Muse",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_se02",
      "state": "connect",
      "connect": {
        "reason": "no_plan",
        "message": "Muse is not available for this account or region yet.",
        "action": {
          "kind": "none",
          "url": "https://ai.meta.com/muse/"
        },
        "launch": {
          "web": "https://ai.meta.com/muse/"
        }
      },
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "meta",
        "profileId": "meta-web",
        "adapterId": "meta-muse-web",
        "accountBindingId": "pab_muse01",
        "vendorBotId": "bot_muse",
        "threadId": "thr_muse01",
        "externalAgentId": "meta-muse:main",
        "agentName": "Muse",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "chrome_profile",
          "offscreen": true,
          "profile": "meta-muse-web"
        },
        "guarantee": "best_effort",
        "verified": null,
        "sources": [
          "lane",
          "channel"
        ]
      },
      "window": {
        "kind": "none",
        "available": false,
        "reason": "no_plan",
        "input": {
          "supported": false,
          "via": "none"
        }
      },
      "pause": null,
      "block": null,
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "connecting": {
      "id": "rs_muse03",
      "runtimeId": "muse",
      "name": "Muse",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_se03",
      "state": "connecting",
      "connect": null,
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "meta",
        "profileId": "meta-web",
        "adapterId": "meta-muse-web",
        "accountBindingId": "pab_muse01",
        "vendorBotId": "bot_muse",
        "threadId": "thr_muse01",
        "externalAgentId": "meta-muse:main",
        "agentName": "Muse",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "chrome_profile",
          "offscreen": true,
          "profile": "meta-muse-web"
        },
        "guarantee": "best_effort",
        "verified": null,
        "sources": [
          "lane",
          "channel"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": false,
        "reason": "connecting",
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": null,
      "block": null,
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "idle": {
      "id": "rs_muse04",
      "runtimeId": "muse",
      "name": "Muse",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_se04",
      "state": "idle",
      "connect": null,
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop",
        "window"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "meta",
        "profileId": "meta-web",
        "adapterId": "meta-muse-web",
        "accountBindingId": "pab_muse01",
        "vendorBotId": "bot_muse",
        "threadId": "thr_muse01",
        "externalAgentId": "meta-muse:main",
        "agentName": "Muse",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "chrome_profile",
          "offscreen": true,
          "profile": "meta-muse-web"
        },
        "guarantee": "best_effort",
        "verified": null,
        "sources": [
          "lane",
          "channel"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": true,
        "reason": null,
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": null,
      "block": null,
      "seq": 12,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "paused": {
      "id": "rs_muse05",
      "runtimeId": "muse",
      "name": "Muse",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_se05",
      "state": "paused",
      "connect": null,
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop",
        "window"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "meta",
        "profileId": "meta-web",
        "adapterId": "meta-muse-web",
        "accountBindingId": "pab_muse01",
        "vendorBotId": "bot_muse",
        "threadId": "thr_muse01",
        "externalAgentId": "meta-muse:main",
        "agentName": "Muse",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "chrome_profile",
          "offscreen": true,
          "profile": "meta-muse-web"
        },
        "guarantee": "best_effort",
        "verified": null,
        "sources": [
          "lane",
          "channel"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": true,
        "reason": null,
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": {
        "reason": "rate_limited",
        "retryAt": "2026-12-04T17:30:00Z"
      },
      "block": null,
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    },
    "blocked_adapter_drift": {
      "id": "rs_muse06",
      "runtimeId": "muse",
      "name": "Muse",
      "host": {
        "sessionId": "ses_host_1",
        "kind": "chat"
      },
      "sessionId": "ses_child_se06",
      "state": "blocked",
      "connect": null,
      "driver": "gateway",
      "terminalId": null,
      "resumable": false,
      "resume": "none",
      "vendorSessionId": null,
      "look": "desktop",
      "looks": [
        "desktop"
      ],
      "avatar": {
        "choice": "official",
        "badge": false
      },
      "banner": {
        "version": "",
        "model": "",
        "plan": "Your account",
        "cwd": "~"
      },
      "gateway": {
        "pack": "meta",
        "profileId": "meta-web",
        "adapterId": "meta-muse-web",
        "accountBindingId": "pab_muse01",
        "vendorBotId": "bot_muse",
        "threadId": "thr_muse01",
        "externalAgentId": "meta-muse:main",
        "agentName": "Muse",
        "host": {
          "kind": "this_device",
          "runtimeId": null,
          "online": true
        },
        "lane": {
          "browser": "chrome_profile",
          "offscreen": true,
          "profile": "meta-muse-web"
        },
        "guarantee": "best_effort",
        "verified": null,
        "sources": [
          "lane",
          "channel"
        ]
      },
      "window": {
        "kind": "cdp",
        "available": false,
        "reason": "blocked",
        "input": {
          "supported": true,
          "via": "cdp_input"
        }
      },
      "pause": null,
      "block": {
        "reason": "adapter_drift",
        "message": "Muse changed and the lane cannot read it. Entry URL is unverified (G-Muse-1).",
        "action": {
          "kind": "launch",
          "url": "https://ai.meta.com/muse/"
        }
      },
      "seq": 0,
      "anchorSeq": 2,
      "createdAt": "2026-12-04T14:40:00Z",
      "lastActiveAt": "2026-12-04T15:10:00Z"
    }
  }
}
"""##
    static let teamBoard = ##"""
{
  "_about": "Team board contract fixture (CONTRACT-vendor-bot-cards.md 4e). Covers every NodeStatus a card can show (new, ready, working, checking, needs_you, done, failed), all three blocked reasons (hop_limit, injection_hold, owner), a paused chain (t-109), claimed and unclaimed cards, botsMayPickUp, files, runtimeSessionId, and every needsYouWhy kind (review, approval, hop_limit, handoff_held, proposed; thread comes from inbox_needs).",
  "board": {
    "view": "board",
    "campaign": {
      "id": "u1-personal",
      "title": "Tasks",
      "intent": "Tasks"
    },
    "summary": {
      "now": [
        "task-t-102",
        "task-t-103",
        "task-t-106",
        "task-t-109"
      ],
      "next": [
        "task-t-101",
        "task-t-107",
        "task-t-108"
      ],
      "proven": {
        "k": 1,
        "n": 13
      },
      "needsYou": [
        "task-t-104",
        "task-t-105",
        "task-t-106",
        "task-t-107",
        "task-t-110"
      ]
    },
    "waves": [
      {
        "depth": 0,
        "nodes": [
          {
            "dagId": "u1-personal",
            "nodeId": "task-t-100",
            "taskId": "t-100",
            "title": "Sketch the launch week plan",
            "status": "new",
            "column": "backlog",
            "assignee": null,
            "bindingType": null,
            "proof": {
              "proven": 0,
              "total": 0
            },
            "blockedBy": [],
            "needsYou": false,
            "needsYouWhy": null,
            "depth": 0,
            "gate": null,
            "owner": null,
            "botsMayPickUp": false,
            "blocked": null,
            "runtimeSessionId": null,
            "files": [],
            "chain": null
          },
          {
            "dagId": "u1-personal",
            "nodeId": "task-t-101",
            "taskId": "t-101",
            "title": "Collect Q1 pricing numbers",
            "status": "ready",
            "column": "todo",
            "assignee": null,
            "bindingType": null,
            "proof": {
              "proven": 0,
              "total": 0
            },
            "blockedBy": [],
            "needsYou": false,
            "needsYouWhy": null,
            "depth": 0,
            "gate": null,
            "owner": null,
            "botsMayPickUp": true,
            "blocked": null,
            "runtimeSessionId": null,
            "files": [
              {
                "fileId": "f_pricing",
                "name": "pricing-q1.xlsx",
                "size": 49152,
                "mime": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
              }
            ],
            "chain": null
          },
          {
            "dagId": "u1-personal",
            "nodeId": "task-t-102",
            "taskId": "t-102",
            "title": "Draft the X post for the cards launch",
            "status": "working",
            "column": "in-progress",
            "assignee": "bot:bot_scout",
            "bindingType": "vendor",
            "proof": {
              "proven": 0,
              "total": 0
            },
            "blockedBy": [],
            "needsYou": false,
            "needsYouWhy": null,
            "depth": 0,
            "gate": null,
            "owner": {
              "kind": "bot",
              "id": "bot_scout",
              "name": "Scout (Grok Bot)"
            },
            "botsMayPickUp": true,
            "blocked": null,
            "runtimeSessionId": "rs_grok01",
            "files": [],
            "chain": {
              "id": "tr_01",
              "hops": 2,
              "limit": 10,
              "paused": false
            }
          },
          {
            "dagId": "u1-personal",
            "nodeId": "task-t-103",
            "taskId": "t-103",
            "title": "Plan the Lisbon weekend",
            "status": "working",
            "column": "in-progress",
            "assignee": "bot:bot_muse",
            "bindingType": "vendor",
            "proof": {
              "proven": 0,
              "total": 0
            },
            "blockedBy": [],
            "needsYou": false,
            "needsYouWhy": null,
            "depth": 0,
            "gate": null,
            "owner": {
              "kind": "bot",
              "id": "bot_muse",
              "name": "Muse"
            },
            "botsMayPickUp": true,
            "blocked": null,
            "runtimeSessionId": "rs_muse01",
            "files": [],
            "chain": {
              "id": "tr_01",
              "hops": 3,
              "limit": 10,
              "paused": false
            }
          },
          {
            "dagId": "u1-personal",
            "nodeId": "task-t-104",
            "taskId": "t-104",
            "title": "Review the pricing sheet before it goes to Priya",
            "status": "checking",
            "column": "in-review",
            "assignee": "bot:bot_duet",
            "bindingType": "vendor",
            "proof": {
              "proven": 0,
              "total": 0
            },
            "blockedBy": [],
            "needsYou": true,
            "needsYouWhy": {
              "kind": "review",
              "ref": "task-t-104"
            },
            "depth": 0,
            "gate": null,
            "owner": {
              "kind": "bot",
              "id": "bot_duet",
              "name": "Claude Duet"
            },
            "botsMayPickUp": false,
            "blocked": null,
            "runtimeSessionId": "rs_duet01",
            "files": [],
            "chain": {
              "id": "tr_02",
              "hops": 1,
              "limit": 10,
              "paused": false
            }
          },
          {
            "dagId": "u1-personal",
            "nodeId": "task-t-105",
            "taskId": "t-105",
            "title": "Book the dinner for four",
            "status": "needs_you",
            "column": "in-review",
            "assignee": "bot:bot_dot",
            "bindingType": "vendor",
            "proof": {
              "proven": 0,
              "total": 0
            },
            "blockedBy": [],
            "needsYou": true,
            "needsYouWhy": {
              "kind": "approval",
              "ref": "ap_d1"
            },
            "depth": 0,
            "gate": {
              "kind": "approval"
            },
            "owner": {
              "kind": "bot",
              "id": "bot_dot",
              "name": "dots"
            },
            "botsMayPickUp": false,
            "blocked": null,
            "runtimeSessionId": "rs_dots01",
            "files": [],
            "chain": {
              "id": "tr_03",
              "hops": 2,
              "limit": 10,
              "paused": false
            }
          },
          {
            "dagId": "u1-personal",
            "nodeId": "task-t-106",
            "taskId": "t-106",
            "title": "Summarize the vendor docs",
            "status": "working",
            "column": "in-progress",
            "assignee": "agent:hermes",
            "bindingType": "hosted",
            "proof": {
              "proven": 0,
              "total": 0
            },
            "blockedBy": [],
            "needsYou": true,
            "needsYouWhy": {
              "kind": "hop_limit",
              "ref": "tr_04"
            },
            "depth": 0,
            "gate": null,
            "owner": {
              "kind": "bot",
              "id": "hermes",
              "name": "Hermes"
            },
            "botsMayPickUp": true,
            "blocked": {
              "reason": "hop_limit",
              "note": "This chain reached its 10 hop limit. Raise the limit or close it."
            },
            "runtimeSessionId": null,
            "files": [],
            "chain": {
              "id": "tr_04",
              "hops": 10,
              "limit": 10,
              "paused": false
            }
          },
          {
            "dagId": "u1-personal",
            "nodeId": "task-t-107",
            "taskId": "t-107",
            "title": "Send the pricing sheet to the partner list",
            "status": "ready",
            "column": "todo",
            "assignee": null,
            "bindingType": null,
            "proof": {
              "proven": 0,
              "total": 0
            },
            "blockedBy": [],
            "needsYou": true,
            "needsYouWhy": {
              "kind": "handoff_held",
              "ref": "rl_2"
            },
            "depth": 0,
            "gate": null,
            "owner": null,
            "botsMayPickUp": true,
            "blocked": {
              "reason": "injection_hold",
              "note": "The handoff note was flagged by the injection screen and was not sent."
            },
            "runtimeSessionId": null,
            "files": [],
            "chain": {
              "id": "tr_05",
              "hops": 4,
              "limit": 10,
              "paused": false
            }
          },
          {
            "dagId": "u1-personal",
            "nodeId": "task-t-108",
            "taskId": "t-108",
            "title": "Call the supplier about the delay",
            "status": "ready",
            "column": "todo",
            "assignee": null,
            "bindingType": null,
            "proof": {
              "proven": 0,
              "total": 0
            },
            "blockedBy": [],
            "needsYou": false,
            "needsYouWhy": null,
            "depth": 0,
            "gate": null,
            "owner": null,
            "botsMayPickUp": false,
            "blocked": {
              "reason": "owner",
              "note": "Held by you until the contract is signed."
            },
            "runtimeSessionId": null,
            "files": [],
            "chain": null
          },
          {
            "dagId": "u1-personal",
            "nodeId": "task-t-109",
            "taskId": "t-109",
            "title": "Rewrite the onboarding emails",
            "status": "working",
            "column": "in-progress",
            "assignee": "bot:bot_scout",
            "bindingType": "vendor",
            "proof": {
              "proven": 0,
              "total": 0
            },
            "blockedBy": [],
            "needsYou": false,
            "needsYouWhy": null,
            "depth": 0,
            "gate": null,
            "owner": {
              "kind": "bot",
              "id": "bot_scout",
              "name": "Scout (Grok Bot)"
            },
            "botsMayPickUp": false,
            "blocked": null,
            "runtimeSessionId": "rs_grok01",
            "files": [],
            "chain": {
              "id": "tr_06",
              "hops": 5,
              "limit": 10,
              "paused": true
            }
          },
          {
            "dagId": "u1-personal",
            "nodeId": "task-t-110",
            "taskId": "t-110",
            "title": "Proposed by Duet: clear 41 GB of cache folders",
            "status": "new",
            "column": "backlog",
            "assignee": null,
            "bindingType": null,
            "proof": {
              "proven": 0,
              "total": 0
            },
            "blockedBy": [],
            "needsYou": true,
            "needsYouWhy": {
              "kind": "proposed",
              "ref": "t-110"
            },
            "depth": 0,
            "gate": null,
            "owner": null,
            "botsMayPickUp": false,
            "blocked": null,
            "runtimeSessionId": null,
            "files": [],
            "chain": null
          },
          {
            "dagId": "u1-personal",
            "nodeId": "task-t-111",
            "taskId": "t-111",
            "title": "Publish the changelog",
            "status": "done",
            "column": "done",
            "assignee": null,
            "bindingType": null,
            "proof": {
              "proven": 3,
              "total": 3
            },
            "blockedBy": [],
            "needsYou": false,
            "needsYouWhy": null,
            "depth": 0,
            "gate": null,
            "owner": null,
            "botsMayPickUp": false,
            "blocked": null,
            "runtimeSessionId": null,
            "files": [],
            "chain": null
          },
          {
            "dagId": "u1-personal",
            "nodeId": "task-t-112",
            "taskId": "t-112",
            "title": "Migrate the old CRM export",
            "status": "failed",
            "column": "done",
            "assignee": null,
            "bindingType": null,
            "proof": {
              "proven": 1,
              "total": 3
            },
            "blockedBy": [],
            "needsYou": false,
            "needsYouWhy": null,
            "depth": 0,
            "gate": null,
            "owner": null,
            "botsMayPickUp": false,
            "blocked": null,
            "runtimeSessionId": null,
            "files": [],
            "chain": null
          }
        ]
      }
    ],
    "columns": [
      {
        "id": "backlog",
        "label": "Backlog",
        "cards": [
          "task-t-100",
          "task-t-110"
        ]
      },
      {
        "id": "todo",
        "label": "To do",
        "cards": [
          "task-t-101",
          "task-t-107",
          "task-t-108"
        ]
      },
      {
        "id": "in-progress",
        "label": "In progress",
        "cards": [
          "task-t-102",
          "task-t-103",
          "task-t-106",
          "task-t-109"
        ]
      },
      {
        "id": "in-review",
        "label": "In review",
        "cards": [
          "task-t-104",
          "task-t-105"
        ]
      },
      {
        "id": "done",
        "label": "Done",
        "cards": [
          "task-t-111",
          "task-t-112"
        ]
      }
    ],
    "viewer": {
      "isOwner": true,
      "canReview": true,
      "canPause": true,
      "canRelease": true
    },
    "_note": "summary lists and columns[].cards hold nodeIds here to keep the fixture short; on the wire summary.* holds full NodeCards (existing shape) and columns[].cards holds full cards."
  },
  "needs_you": {
    "view": "needs_you",
    "viewer": {
      "isOwner": true,
      "canReview": true,
      "canPause": true,
      "canRelease": true
    },
    "cards": [
      {
        "dagId": "u1-personal",
        "nodeId": "task-t-104",
        "taskId": "t-104",
        "title": "Review the pricing sheet before it goes to Priya",
        "status": "checking",
        "column": "in-review",
        "assignee": "bot:bot_duet",
        "bindingType": "vendor",
        "proof": {
          "proven": 0,
          "total": 0
        },
        "blockedBy": [],
        "needsYou": true,
        "needsYouWhy": {
          "kind": "review",
          "ref": "task-t-104"
        },
        "depth": 0,
        "gate": null,
        "owner": {
          "kind": "bot",
          "id": "bot_duet",
          "name": "Claude Duet"
        },
        "botsMayPickUp": false,
        "blocked": null,
        "runtimeSessionId": "rs_duet01",
        "files": [],
        "chain": {
          "id": "tr_02",
          "hops": 1,
          "limit": 10,
          "paused": false
        }
      },
      {
        "dagId": "u1-personal",
        "nodeId": "task-t-105",
        "taskId": "t-105",
        "title": "Book the dinner for four",
        "status": "needs_you",
        "column": "in-review",
        "assignee": "bot:bot_dot",
        "bindingType": "vendor",
        "proof": {
          "proven": 0,
          "total": 0
        },
        "blockedBy": [],
        "needsYou": true,
        "needsYouWhy": {
          "kind": "approval",
          "ref": "ap_d1"
        },
        "depth": 0,
        "gate": {
          "kind": "approval"
        },
        "owner": {
          "kind": "bot",
          "id": "bot_dot",
          "name": "dots"
        },
        "botsMayPickUp": false,
        "blocked": null,
        "runtimeSessionId": "rs_dots01",
        "files": [],
        "chain": {
          "id": "tr_03",
          "hops": 2,
          "limit": 10,
          "paused": false
        }
      },
      {
        "dagId": "u1-personal",
        "nodeId": "task-t-106",
        "taskId": "t-106",
        "title": "Summarize the vendor docs",
        "status": "working",
        "column": "in-progress",
        "assignee": "agent:hermes",
        "bindingType": "hosted",
        "proof": {
          "proven": 0,
          "total": 0
        },
        "blockedBy": [],
        "needsYou": true,
        "needsYouWhy": {
          "kind": "hop_limit",
          "ref": "tr_04"
        },
        "depth": 0,
        "gate": null,
        "owner": {
          "kind": "bot",
          "id": "hermes",
          "name": "Hermes"
        },
        "botsMayPickUp": true,
        "blocked": {
          "reason": "hop_limit",
          "note": "This chain reached its 10 hop limit. Raise the limit or close it."
        },
        "runtimeSessionId": null,
        "files": [],
        "chain": {
          "id": "tr_04",
          "hops": 10,
          "limit": 10,
          "paused": false
        }
      },
      {
        "dagId": "u1-personal",
        "nodeId": "task-t-107",
        "taskId": "t-107",
        "title": "Send the pricing sheet to the partner list",
        "status": "ready",
        "column": "todo",
        "assignee": null,
        "bindingType": null,
        "proof": {
          "proven": 0,
          "total": 0
        },
        "blockedBy": [],
        "needsYou": true,
        "needsYouWhy": {
          "kind": "handoff_held",
          "ref": "rl_2"
        },
        "depth": 0,
        "gate": null,
        "owner": null,
        "botsMayPickUp": true,
        "blocked": {
          "reason": "injection_hold",
          "note": "The handoff note was flagged by the injection screen and was not sent."
        },
        "runtimeSessionId": null,
        "files": [],
        "chain": {
          "id": "tr_05",
          "hops": 4,
          "limit": 10,
          "paused": false
        }
      },
      {
        "dagId": "u1-personal",
        "nodeId": "task-t-110",
        "taskId": "t-110",
        "title": "Proposed by Duet: clear 41 GB of cache folders",
        "status": "new",
        "column": "backlog",
        "assignee": null,
        "bindingType": null,
        "proof": {
          "proven": 0,
          "total": 0
        },
        "blockedBy": [],
        "needsYou": true,
        "needsYouWhy": {
          "kind": "proposed",
          "ref": "t-110"
        },
        "depth": 0,
        "gate": null,
        "owner": null,
        "botsMayPickUp": false,
        "blocked": null,
        "runtimeSessionId": null,
        "files": [],
        "chain": null
      }
    ]
  },
  "by_bot": {
    "view": "by_bot",
    "viewer": {
      "isOwner": true,
      "canReview": true,
      "canPause": true,
      "canRelease": true
    },
    "bots": [
      {
        "botId": "bot_scout",
        "name": "Scout (Grok Bot)",
        "kind": "vendor",
        "runtimeSessionId": "rs_grok01",
        "state": "needs_approval",
        "cards": [
          "task-t-102",
          "task-t-109"
        ]
      },
      {
        "botId": "bot_muse",
        "name": "Muse",
        "kind": "vendor",
        "runtimeSessionId": "rs_muse01",
        "state": "needs_approval",
        "cards": [
          "task-t-103"
        ]
      },
      {
        "botId": "bot_duet",
        "name": "Claude Duet",
        "kind": "vendor",
        "runtimeSessionId": "rs_duet01",
        "state": "needs_approval",
        "cards": [
          "task-t-104"
        ]
      },
      {
        "botId": "bot_dot",
        "name": "dots",
        "kind": "vendor",
        "runtimeSessionId": "rs_dots01",
        "state": "needs_approval",
        "cards": [
          "task-t-105"
        ]
      },
      {
        "botId": "hermes",
        "name": "Hermes",
        "kind": "runtime",
        "runtimeSessionId": null,
        "state": "live",
        "cards": [
          "task-t-106"
        ]
      }
    ],
    "unassigned": [
      "task-t-100",
      "task-t-101",
      "task-t-107",
      "task-t-108",
      "task-t-110"
    ]
  },
  "responses": {
    "claim_ok": {
      "status": 200,
      "body": {
        "card": {
          "nodeId": "task-t-101",
          "owner": {
            "kind": "bot",
            "id": "bot_scout",
            "name": "Scout (Grok Bot)"
          }
        }
      }
    },
    "claim_conflict": {
      "status": 409,
      "body": {
        "error": "already_claimed",
        "owner": {
          "kind": "bot",
          "id": "bot_scout",
          "name": "Scout (Grok Bot)"
        }
      }
    },
    "claim_not_allowed_for_plain_bot": {
      "status": 200,
      "toolError": {
        "code": "not_allowed",
        "message": "This bot proposes. The owner claims. Use comment."
      }
    },
    "move_to_done_refused": {
      "status": 200,
      "toolError": {
        "code": "not_allowed",
        "message": "Only you move a task to Done."
      }
    },
    "tag_wake": {
      "started": {
        "status": 202,
        "body": {
          "wake": "started"
        }
      },
      "waiting": {
        "status": 202,
        "body": {
          "wake": "waiting"
        }
      },
      "held": {
        "status": 202,
        "body": {
          "wake": "held"
        }
      },
      "paused": {
        "status": 202,
        "body": {
          "wake": "paused"
        }
      },
      "hop_limit": {
        "status": 202,
        "body": {
          "wake": "hop_limit"
        }
      }
    },
    "pause_chain": {
      "status": 200,
      "body": {
        "chain": {
          "id": "tr_06",
          "hops": 5,
          "limit": 10,
          "paused": true
        }
      }
    },
    "raise_limit": {
      "status": 200,
      "body": {
        "chain": {
          "id": "tr_04",
          "hops": 10,
          "limit": 15,
          "paused": false
        }
      }
    }
  },
  "handoffPayload": {
    "task": {
      "id": "task-t-101",
      "title": "Collect Q1 pricing numbers",
      "description": "Pull the Q1 prices from the attached sheet and list changes.",
      "column": "todo"
    },
    "files": [
      {
        "fileId": "f_pricing",
        "name": "pricing-q1.xlsx"
      }
    ],
    "note": "Start with the enterprise tier.",
    "from": "bot_scout",
    "chain": {
      "hops": 3,
      "limit": 10
    },
    "_fence": "untrusted"
  },
  "reportResultExamples": [
    {
      "taskId": "task-t-101",
      "status": "done",
      "result": "Prices changed for 2 of 5 tiers. Sheet updated.",
      "nextBot": null
    },
    {
      "taskId": "task-t-101",
      "status": "handoff",
      "result": "Numbers are ready for the partner email.",
      "nextBot": "bot_duet"
    },
    {
      "taskId": "task-t-105",
      "status": "needs_approval",
      "result": "Card hold needs your OK.",
      "nextBot": null
    },
    {
      "taskId": "task-t-103",
      "status": "blocked",
      "result": "Muse is signed out.",
      "nextBot": null
    }
  ],
  "botToolList": [
    "list_tasks",
    "claim_task",
    "move_task",
    "comment",
    "attach_file",
    "read_file",
    "tag_bot",
    "report_result"
  ],
  "existingVendorTools": [
    "ask_bot",
    "post_result",
    "read_thread",
    "list_threads",
    "get_ticket",
    "list_open_tickets",
    "send_text",
    "start_call",
    "send_email",
    "post_message",
    "twin_context",
    "twin_propose",
    "memory_questions",
    "memory_ask",
    "memory_answer"
  ]
}
"""##
}
#endif
