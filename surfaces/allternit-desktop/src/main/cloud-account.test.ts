import { describe, expect, it } from 'vitest';
import { cloudAccountMismatch } from './cloud-account.js';

describe('cloudAccountMismatch', () => {
  const paired = { userId: 'user_a', userEmail: 'a@example.com' };

  it('accepts the account the device is paired to', () => {
    expect(cloudAccountMismatch(paired, 'user_a', 'a@example.com')).toBeNull();
  });

  // 12-20: a Mac paired to one account was renewed with another; the message
  // must name both so the person can tell which sign-in went wrong.
  it('refuses another account and names both accounts', () => {
    expect(cloudAccountMismatch(paired, 'user_b', 'b@example.com')).toBe(
      'You signed in as b@example.com. This computer is paired to a@example.com. Sign in as a@example.com, or log out to switch.',
    );
  });

  it('still names the paired account when the signed-in email is unknown', () => {
    expect(cloudAccountMismatch(paired, 'user_b')).toBe(
      'You signed in as a different account. This computer is paired to a@example.com. Sign in as a@example.com, or log out to switch.',
    );
  });

  it('does not show a synthetic device email', () => {
    const synthetic = { userId: 'user_a', userEmail: 'user_a@users.allternit.local' };
    expect(cloudAccountMismatch(synthetic, 'user_b', 'b@example.com')).toBe(
      'You signed in as b@example.com, which is not the account this computer is paired to. Sign in with that account, or log out to switch.',
    );
  });

  it('refuses a sign-in without an account', () => {
    expect(cloudAccountMismatch(paired, '')).toBe('Sign-in did not return an account.');
  });
});
