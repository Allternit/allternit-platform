import { dialog, ipcMain, type BrowserWindow, type IpcMainInvokeEvent } from 'electron';

/**
 * Desktop side of the vendor bot runtime card (plan step 16).
 *
 *  - `vendor-card:confirm-relaunch`: native consent before `relaunch_app`
 *    (gateway AAI op `app.relaunch` needs `consent: true`). Cancel sends nothing.
 *  - `vendor-card:show-signin`: brings the lane's own sign-in window forward once
 *    per runtime session. The lane is a real Chrome window placed off screen
 *    (#3617); showing it means moving it on screen, which the gateway must do.
 *    Never reads cookies or profile data.
 */
export interface VendorCardOptions {
  mainWindow: () => BrowserWindow | null;
  isAppSender: (event: IpcMainInvokeEvent) => boolean;
  /**
   * Move the lane window on screen and focus it. Return false when the gateway has
   * no such route yet. Not built in the gateway as of #3617 (routes/window.ts has
   * start, frame, input, stop only).
   */
  showLaneWindow?: (sessionId: string, laneKey: string) => Promise<boolean>;
}

const clean = (v: unknown, max = 80): string =>
  typeof v === 'string' ? v.replace(/[\u0000-\u001f<>]/g, '').trim().slice(0, max) : '';

export function relaunchConsentText(appName: string): string {
  return `${appName} will quit and reopen so Allternit can see it. Unsaved work in ${appName} may be lost.`;
}

export function installVendorCard(options: VendorCardOptions) {
  const shown = new Set<string>();

  ipcMain.handle('vendor-card:confirm-relaunch', async (event, input: unknown): Promise<boolean> => {
    if (!options.isAppSender(event)) return false;
    const name = clean((input as { app?: unknown } | null)?.app) || 'The app';
    const parent = options.mainWindow();
    const opts = {
      type: 'warning' as const,
      buttons: ['Reopen', 'Cancel'],
      defaultId: 1,
      cancelId: 1,
      message: relaunchConsentText(name),
      noLink: true,
    };
    const r = parent && !parent.isDestroyed() ? await dialog.showMessageBox(parent, opts) : await dialog.showMessageBox(opts);
    return r.response === 0;
  });

  ipcMain.handle('vendor-card:show-signin', async (event, input: unknown): Promise<{ shown: boolean; reason?: string }> => {
    if (!options.isAppSender(event)) return { shown: false, reason: 'forbidden' };
    const i = (input ?? {}) as { sessionId?: unknown; laneKey?: unknown };
    const sessionId = clean(i.sessionId, 120);
    const laneKey = clean(i.laneKey, 120);
    if (!sessionId || !laneKey) return { shown: false, reason: 'bad_input' };
    if (shown.has(sessionId)) return { shown: true };
    if (!options.showLaneWindow) return { shown: false, reason: 'gateway_route_missing' };
    const ok = await options.showLaneWindow(sessionId, laneKey).catch(() => false);
    if (!ok) return { shown: false, reason: 'gateway_route_missing' };
    shown.add(sessionId);
    return { shown: true };
  });
}
