import { BrowserWindow, ipcMain, screen, type IpcMainEvent } from 'electron';
import { isTrustedAppUrl } from './security.js';

const phases = { listening: 'Listening', hearing: 'Hearing you', thinking: 'Thinking', speaking: 'Speaking' };
type Status = {
  token: string;
  phase: keyof typeof phases;
  muted: boolean;
  active: boolean;
  side: 'left' | 'right' | 'center';
};

export function parseVoiceFloat(value: unknown): Status | null {
  if (!value || typeof value !== 'object') return null;
  const { token, phase, muted, active, side } = value as Record<string, unknown>;
  if (typeof token !== 'string' || !/^[a-f0-9-]{36}$/i.test(token) ||
      typeof phase !== 'string' || !Object.prototype.hasOwnProperty.call(phases, phase) ||
      typeof muted !== 'boolean' || typeof active !== 'boolean' ||
      (side !== 'left' && side !== 'right' && side !== 'center')) return null;
  return { token, phase: phase as Status['phase'], muted, active, side };
}

// No preload, page script, transcript, arbitrary labels or session identifiers.
function html(s: Status, revision: number) {
  const link = (action: string, title: string) => `<a href="voice-float://${revision}/${action}">${title}</a>`;
  return `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'">
<style>
body{font:13px -apple-system,system-ui,sans-serif;margin:4px;color:#201f1e;user-select:none}
div{display:flex;align-items:center;gap:5px;padding:5px 6px 5px 13px;background:#fffffff5;border-radius:30px;border:1px solid #8884;box-shadow:0 2px 4px #0002}
b{font-weight:550;flex:1;white-space:nowrap}a{color:inherit;text-decoration:none;border-radius:18px;padding:7px 9px;background:#8882;font-size:12px}a:hover{background:#8884}
i{height:13px;width:13px;border-radius:50%;background:radial-gradient(circle at 35% 25%,#ffdda7,#d35f38)}
@media(prefers-color-scheme:dark){body{color:white}div{background:#222224f5}}
</style><div><i></i><b>${s.muted ? 'Mic muted' : phases[s.phase]}</b>${link('show','Allternit')}${s.muted ? '' : link('mute','Mute')}${s.active ? link('stop','Stop reply') : ''}${link('end','End voice')}</div>`;
}

export function installVoiceFloat(main: () => BrowserWindow | null) {
  let owner: BrowserWindow | null = null;
  let panel: BrowserWindow | null = null;
  let status: Status | null = null;
  let revision = 0;
  const trusted = (event: IpcMainEvent) => {
    const app = main();
    return app && !app.isDestroyed() && event.sender === app.webContents &&
      event.senderFrame === app.webContents.mainFrame && isTrustedAppUrl(event.senderFrame?.url ?? '') ? app : null;
  };
  function reset() {
    revision++;
    status = null;
    if (panel && !panel.isDestroyed()) panel.destroy();
    panel = null;
    if (owner && !owner.isDestroyed()) {
      owner.off('focus', refresh);
      owner.off('blur', refresh);
      owner.off('closed', reset);
      owner.webContents.off('did-start-navigation', navigation);
      owner.webContents.off('render-process-gone', reset);
    }
    owner = null;
  }
  function navigation(_event: unknown, _url: string, inPlace: boolean, mainFrame: boolean) {
    if (mainFrame && !inPlace) reset();
  }
  function refresh() {
    const app = owner;
    const s = status;
    const version = ++revision;
    if (!app || app.isDestroyed() || !s || app !== main() || !isTrustedAppUrl(app.webContents.getURL())) return reset();
    if (app.isFocused()) { panel?.hide(); return; }
    if (!panel || panel.isDestroyed()) {
      const win = new BrowserWindow({
        title: 'Allternit Voice', width: 390, height: 54, show: false, frame: false,
        transparent: true, resizable: false, focusable: false, skipTaskbar: true, alwaysOnTop: true,
        hasShadow: false, fullscreenable: false, type: process.platform === 'darwin' ? 'panel' : undefined,
        webPreferences: { contextIsolation: true, sandbox: true, nodeIntegration: false },
      });
      panel = win;
      win.setContentProtection(true);
      win.setVisibleOnAllWorkspaces(true, { visibleOnFullScreen: true, skipTransformProcessType: true });
      win.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
      win.webContents.on('will-navigate', (event, url) => {
        event.preventDefault();
        const match = /^voice-float:\/\/(\d+)\/(show|mute|stop|end)$/.exec(url);
        if (!match || Number(match[1]) !== revision || panel !== win || !status ||
            !owner || owner.isDestroyed() || owner !== main() || !isTrustedAppUrl(owner.webContents.getURL())) return;
        const action = match[2];
        if (action === 'show') {
          if (owner.isMinimized()) owner.restore();
          owner.show();
          owner.focus();
          return;
        }
        owner.webContents.send('voice-float:action', status.token, action);
      });
      win.on('closed', () => { if (panel === win) panel = null; });
    }
    const win = panel;
    const area = screen.getDisplayMatching(app.getBounds()).workArea;
    const width = Math.min(390, area.width);
    const room = area.width - width;
    const x = s.side === 'center' ? Math.floor(room / 2) : s.side === 'left' ? Math.min(room, 12) : Math.max(0, room - 12);
    // Leave the separate computer-run safety pill accessible at the top edge.
    win.setBounds({ x: area.x + x, y: area.y + 44, width, height: 54 });
    void win.loadURL('data:text/html;charset=utf-8,' + encodeURIComponent(html(s, version))).then(() => {
      if (revision === version && panel === win && !app.isDestroyed() && !app.isFocused()) win.showInactive();
    }).catch(() => { if (revision === version) reset(); });
  }
  ipcMain.on('voice-float:update', (event, raw: unknown) => {
    const app = trusted(event);
    const next = parseVoiceFloat(raw);
    if (!app || !next) return;
    if (owner !== app) {
      reset();
      owner = app;
      app.on('focus', refresh);
      app.on('blur', refresh);
      app.once('closed', reset);
      app.webContents.on('did-start-navigation', navigation);
      app.webContents.on('render-process-gone', reset);
    }
    status = next;
    refresh();
  });
  ipcMain.on('voice-float:hide', (event, token: unknown) => {
    if (owner && trusted(event) === owner && token === status?.token) reset();
  });
}
