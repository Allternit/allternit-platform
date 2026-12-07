/**
 * Window-control IPC targets (D2-15e-ipc). A window-control call acts on the window that sent it,
 * from its main frame only. Never on "the" main window: the Island, pill and companion windows load
 * the same preload, and a second workspace window must not move the first.
 */
import type { BrowserWindow } from 'electron';

type SenderEvent = {
  sender: { mainFrame: unknown; isDestroyed?: () => boolean };
  senderFrame?: unknown;
};

/** The sender's own window, or null when the call came from a sub-frame or a gone window. */
export function senderWindow(
  event: SenderEvent,
  fromWebContents: (sender: never) => BrowserWindow | null,
): BrowserWindow | null {
  if (event.senderFrame !== event.sender.mainFrame) return null;
  if (event.sender.isDestroyed?.()) return null;
  const win = fromWebContents(event.sender as never);
  return win && !win.isDestroyed() ? win : null;
}

/** Same, limited to workspace windows (full screen is for those; secondary overlays are not fullscreenable). */
export function senderMainWindow(
  event: SenderEvent,
  fromWebContents: (sender: never) => BrowserWindow | null,
  isMainWindow: (win: BrowserWindow) => boolean,
): BrowserWindow | null {
  const win = senderWindow(event, fromWebContents);
  return win && isMainWindow(win) ? win : null;
}
