/** Read-only console projection of the approved, shared Interpret v1 contract. */
import { api, AllternitApiError } from './api-client';
import { LIMITS, type Capabilities, type Capability, type Code, type Usage } from './interpret-contract';
export { LIMITS };
export type { Capabilities, Capability, Usage };
export const LANGUAGES = [
  ['so', 'Somali'], ['en', 'English'], ['am', 'Amharic'],
  ['om', 'Oromo'], ['ar', 'Arabic'], ['es', 'Spanish'],
] as const;
export const OPERATIONS = [
  ['text', 'Text'], ['vision', 'Images and video'], ['stt', 'Listening'],
  ['tts', 'Spoken output'], ['liveStt', 'Live listening'],
] as const;

const REASONS: Record<Code, string> = {
  'guest-turns-exhausted': 'The guest has used all available turns.',
  unauthorized: 'Sign in again to view your account.',
  forbidden: 'This account does not have access.',
  'not-found': 'Interpret is not available for this account or deployment.',
  'invalid-request': 'The request was rejected.',
  'language-unsupported': 'This language operation is unsupported.',
  'provider-unconfigured': 'Interpret needs service setup. Contact support.',
  'capability-unverified': 'This language feature is still being checked.',
  'provider-unavailable': 'Interpret is temporarily unavailable. Try refreshing later.',
  'provider-rate-limited': 'Interpret is busy. Try refreshing later.',
  'provider-protocol-error': 'Interpret could not complete the request. Try again later.',
  credits_required: 'This account requires credits.',
  credits_exhausted: 'This account has exhausted its credits.',
  'usage-cap-reached': 'The account usage cap has been reached.',
  'policy-unconfigured': 'Your account needs service setup. Contact support.',
  'storage-unavailable': 'Service storage is unavailable. Try refreshing later.',
  'media-invalid': 'The media is invalid.',
  'media-too-large': 'The media exceeds the server limit.',
  'media-not-ready': 'The media is not ready.',
  'context-expired': 'The attached context has expired.',
  'revision-conflict': 'The resource has changed. Refresh to view it.',
  'idempotency-conflict': 'The operation conflicts with an earlier request.',
  'operation-in-progress': 'The operation is still in progress.',
  'outcome-unknown': 'The earlier request is still being checked.',
  'ticket-expired': 'The connection ticket has expired.',
  'ticket-used': 'The connection ticket has already been used.',
  'track-in-use': 'The conversation track is in use.',
  'audio-sequence-gap': 'The audio sequence is incomplete.',
  'replay-expired': 'The event replay has expired.',
  'device-capability-required': 'Audio needs to be checked on your device.',
};
export function reasonText(code?: Code): string {
  return code ? REASONS[code] : 'No reason was reported by the server.';
}
function object(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}
function reason(value: unknown): boolean {
  return value === undefined || (typeof value === 'string' && Object.hasOwn(REASONS, value));
}
function boundedString(value: unknown, max: number): value is string {
  return typeof value === 'string' && value.length > 0 && Array.from(value).length <= max;
}
function nonnegative(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}
function validUsage(value: unknown): value is Usage {
  if (!object(value)) return false;
  return typeof value.allowed === 'boolean' && reason(value.reason)
    && boundedString(value.policyVersion, 128)
    && typeof value.periodEndsAt === 'string'
    && /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|\+00:00)$/.test(value.periodEndsAt)
    && Number.isFinite(Date.parse(value.periodEndsAt))
    && ['remainingInputMs', 'remainingOutputMs', 'remainingTurns', 'remainingSpendMicrousd']
      .every(key => nonnegative(value[key]));
}
function validCapability(value: unknown): value is Capability {
  return object(value)
    && ['ready', 'unconfigured', 'unverified', 'unsupported', 'degraded'].includes(String(value.state))
    && reason(value.reason)
    && (value.provider === undefined || ['openrouter', 'azure', 'addis'].includes(String(value.provider)))
    && (value.validationId === undefined || boundedString(value.validationId, 128));
}
function validCapabilities(value: unknown): value is Capabilities {
  if (!object(value) || value.version !== 1 || !boundedString(value.revision, 128)
    || !validUsage(value.usage) || !object(value.languages) || !object(value.limits)
    || !validCapability(value.twoPerson) || !validCapability(value.humanHandoff)) return false;
  const languages = value.languages;
  const limits = value.limits;
  return LANGUAGES.every(([language]) => {
    const entry = languages[language];
    return object(entry) && OPERATIONS.every(([operation]) => validCapability(entry[operation]));
  }) && (Object.keys(LIMITS) as Array<keyof typeof LIMITS>).every(key =>
    nonnegative(limits[key]) && limits[key] <= LIMITS[key]);
}
export async function getInterpretCapabilities(signal?: AbortSignal): Promise<Capabilities> {
  const value = await api.getHosted<unknown>('/api/v1/interpret/capabilities', signal);
  if (!validCapabilities(value)) throw new Error('Interpret returned an invalid v1 capability response. Refresh later or contact support.');
  return value;
}
export async function getInterpretUsage(signal?: AbortSignal): Promise<Usage> {
  const value = await api.getHosted<unknown>('/api/v1/interpret/usage', signal);
  if (!validUsage(value)) throw new Error('Interpret returned an invalid v1 usage response. Refresh later or contact support.');
  return value;
}
export function interpretError(error: unknown): string {
  if (error instanceof AllternitApiError) {
    const code = error.code;
    if (code && Object.hasOwn(REASONS, code)) return REASONS[code as Code];
    if (error.isAuthError()) return 'Sign in again to view your Interpret account.';
    if (error.statusCode === 404) return REASONS['not-found'];
    return 'Unable to load Interpret from the cloud service. Refresh later or contact support.';
  }
  // Never echo provider messages, URLs, credentials or arbitrary server response bodies.
  if (error instanceof Error && error.message.startsWith('Interpret returned an invalid v1 ')) return 'Interpret status could not be read. Refresh later or contact support.';
  return 'Unable to load Interpret. Check your connection and refresh.';
}

export const STATUS_LABELS: Record<Capability['state'], string> = {
  ready: 'Ready', unconfigured: 'Setup needed', unverified: 'Not ready',
  unsupported: 'Unavailable', degraded: 'Unavailable',
};
export function directionStatus(capabilities: Capability[]): string {
  if (capabilities.some(item => item.state === 'unsupported' || item.state === 'degraded')) return 'Unavailable';
  if (capabilities.some(item => item.state === 'unconfigured')) return 'Setup needed';
  if (capabilities.some(item => item.state === 'unverified')) return 'Not ready';
  return 'Ready';
}
