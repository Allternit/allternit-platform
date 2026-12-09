import { authManager } from './auth-manager.js';
import { guardHostDelete as guard } from '../shared/host-delete-guard.js';
import type { HostDeleteBinding } from '../shared/host-delete-binding.js';

export const guardHostDelete = (binding?: HostDeleteBinding): (() => void) => guard(binding, authManager);

/** Bound sends carry metadata in the URL because Chromium strips redirect headers. */
export function guardProtocolDelete(request: Request, url: URL, trusted: (url: string) => boolean): () => void {
  const value = url.searchParams.get('allternit_delete_binding');
  if (value === null) return () => {};
  url.searchParams.delete('allternit_delete_binding');
  const origin = request.headers.get('origin');
  const referrer = request.headers.get('referer') || request.referrer;
  if (!(origin && origin !== 'null' && trusted(origin)) && !(referrer && trusted(referrer))) throw new Error('Untrusted bound worktree sender');
  if (value.length > 4096) throw new Error('Invalid worktree binding');
  const binding = JSON.parse(value) as HostDeleteBinding;
  if (!binding || typeof binding !== 'object') throw new Error('Invalid worktree binding');
  const check = guardHostDelete(binding);
  return () => { if (request.signal.aborted) throw new Error('DeleteContextError: worktree removal was cancelled before dispatch'); check(); };
}
