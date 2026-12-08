import { describe, expect, it } from 'vitest';
import { guardHostDelete, type HostDeleteAuthority } from './host-delete-guard.js';
import type { HostDeleteBinding } from './host-delete-binding.js';

function fixture() {
  let epoch = 1;
  let user = 'owner-a';
  const authority: HostDeleteAuthority = {
    getDeletionSessionEpoch: () => epoch,
    getSessionSnapshot: () => ({ userId: user, runtimeId: 'desktop-a', clientId: 'client-a' }),
    getDeletionSessionIdentity: () => ({ userId: user, sessionId: 'session-a', organizationId: null }),
  };
  const binding: HostDeleteBinding = { owner: user, org: null, session: 'session-a', runtime: 'selected-remote', target: 'cloud', hostRuntime: 'desktop-a', hostEpoch: epoch };
  return { authority, binding, switchTo: (value: string) => { user = value; epoch += 1; } };
}

describe('bound Desktop deletion at the provider boundary', () => {
  it('removes the captured resource when the real host identity stays valid', async () => {
    const { authority, binding } = fixture();
    const records = new Map([['original', 'paired'], ['other', 'paired']]);
    const check = guardHostDelete(binding, authority);
    await Promise.resolve(); // provider setup
    check();
    records.delete('original');
    expect([...records.keys()]).toEqual(['other']);
  });

  it('preserves both accounts when auth switches during asynchronous setup, including A to B to A', async () => {
    const f = fixture();
    const records = new Map([['owner-a', 'paired'], ['owner-b', 'paired']]);
    const check = guardHostDelete(f.binding, f.authority);
    const operation = async () => {
      await Promise.resolve();
      check();
      records.delete(f.binding.owner!);
    };
    const pending = operation();
    f.switchTo('owner-b');
    f.switchTo('owner-a');
    await expect(pending).rejects.toThrow('DeleteContextError');
    expect([...records.keys()]).toEqual(['owner-a', 'owner-b']);
  });

  it('rejects a renderer owner, session, org or host that is not the real authority', () => {
    const f = fixture();
    for (const changed of [{ owner: 'owner-b' }, { session: 'session-b' }, { org: 'org-b' }, { hostRuntime: 'desktop-b' }, { hostEpoch: 2 }]) {
      expect(() => guardHostDelete({ ...f.binding, ...changed }, f.authority)).toThrow('DeleteContextError');
    }
  });
});
