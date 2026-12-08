import type { HostDeleteBinding } from './host-delete-binding.js';

export interface HostDeleteAuthority {
  getDeletionSessionEpoch(): number;
  getSessionSnapshot(): { userId: string; organizationId?: string; runtimeId: string; clientId: string } | null;
  getDeletionSessionIdentity(): { sessionId: string; userId: string; organizationId: string | null } | null;
}

/** The renderer supplies an expectation, never authority or credentials. */
export function guardHostDelete(binding: HostDeleteBinding | undefined, authManager: HostDeleteAuthority): () => void {
  if (!binding) return () => {}; // legacy callers retain their contract
  const epoch = authManager.getDeletionSessionEpoch();
  const initial = authManager.getSessionSnapshot();
  const clerk = authManager.getDeletionSessionIdentity();
  const check = () => {
    const current = authManager.getSessionSnapshot();
    const now = authManager.getDeletionSessionIdentity();
    if (binding.hostEpoch !== epoch || binding.hostRuntime !== initial?.runtimeId || epoch !== authManager.getDeletionSessionEpoch() || !initial || !current || !['local', 'cloud'].includes(binding.target) || !binding.owner
      || binding.owner !== current.userId || binding.org !== (current.organizationId ?? null)
      || (binding.session !== null && (!now || binding.session !== now.sessionId || now.userId !== current.userId || now.organizationId !== (current.organizationId ?? null)))
      || initial.userId !== current.userId || initial.runtimeId !== current.runtimeId
      || initial.clientId !== current.clientId || initial.organizationId !== current.organizationId
      || JSON.stringify(clerk) !== JSON.stringify(now)) {
      throw new Error('DeleteContextError: the Desktop account, session or computer changed. Refresh the original context before retrying.');
    }
  };
  check();
  return check;
}
