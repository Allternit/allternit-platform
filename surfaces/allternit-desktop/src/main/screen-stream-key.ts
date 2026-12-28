/**
 * The key allternit-api presents to phone-remote's `/stream`
 * (docs/contracts/CONTRACT-computer-stream-2026-12-27.md, section 8).
 * Made once per launch and passed only in the environment of those two
 * processes. Never log it or write it down.
 */

import { randomBytes } from 'node:crypto';

const key = randomBytes(32).toString('base64url');

export function screenStreamEnv(): { ALLTERNIT_SCREEN_STREAM_KEY: string } {
  return { ALLTERNIT_SCREEN_STREAM_KEY: key };
}
