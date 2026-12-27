/**
 * Renewing the cloud (Clerk) sign-in of a paired device: only the account the
 * device is paired to may be used, or cloud calls would act for someone else.
 */

export type CloudReconnectResult = { ok: true } | { ok: false; error: string };

const SYNTHETIC_EMAIL_SUFFIX = '@users.allternit.local';

function realEmail(email: string | null | undefined): string | null {
  return email && email.includes('@') && !email.endsWith(SYNTHETIC_EMAIL_SUFFIX) ? email : null;
}

/**
 * Why a renewed Clerk sign-in can't be used for this device, or null when it
 * can. The message names both accounts when their emails are known, so the
 * person can see which one they used and which one the computer expects.
 */
export function cloudAccountMismatch(
  paired: { userId: string; userEmail?: string },
  signedInUserId: string,
  signedInEmail?: string | null,
): string | null {
  if (!signedInUserId) return 'Sign-in did not return an account.';
  if (signedInUserId === paired.userId) return null;
  const signedIn = realEmail(signedInEmail) ?? 'a different account';
  const pairedTo = realEmail(paired.userEmail);
  if (!pairedTo) {
    return `You signed in as ${signedIn}, which is not the account this computer is paired to. Sign in with that account, or log out to switch.`;
  }
  return `You signed in as ${signedIn}. This computer is paired to ${pairedTo}. Sign in as ${pairedTo}, or log out to switch.`;
}
