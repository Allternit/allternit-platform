/**
 * User presence for kernel approvals on Desktop (CONTRACT.md section 12.3).
 *
 * The D16 window proof (human-proof.ts) says a request came through the app
 * window. On Desktop the model's shell runs as the same OS user, so before an
 * AllternitOS approval is APPROVED, Electron main also asks the OS to confirm
 * a person is at the computer:
 *
 * - macOS: Touch ID (`systemPreferences.promptTouchID`).
 * - Windows: Windows Hello (WinRT `UserConsentVerifier`, through Windows
 *   PowerShell, since Electron has no API for it).
 * - AllternitOS host (ALLTERNIT_OS_HOST=1, PLAN-2026-12-19 D8): "os_passcode".
 *   The person types the device passcode in the lock UI; the in-image
 *   authority returns a 60 s Ed25519 person proof (osp1, os-accounts.ts),
 *   which main appends to the presence header as `<v1 proof>~<osp1 proof>`.
 *   allternit-api checks both halves in OS host (authority/os_person.rs).
 * - Anywhere neither is set up (Linux, a Mac without Touch ID, a PC without
 *   Hello): the approve is refused with a clear message. Never a silent pass.
 *   The person can approve from the web or phone app, which use their Clerk
 *   session.
 *
 * On success main attaches `X-Allternit-Presence-Proof` (minted below with the
 * per-launch human-proof secret, see backend-manager.ts) and allternit-api
 * checks it (`cmd/allternit-api/src/authority/presence.rs`). Deny needs no
 * presence.
 */
import { execFile } from 'child_process';
import * as crypto from 'crypto';
import { isOsHost } from './os-host.js';

export const PRESENCE_PROOF_HEADER = 'X-Allternit-Presence-Proof';
export const KERNEL_RESOLVE_PATH = '/api/v1/kernel/approvals/resolve';
/** Proof lifetime; allternit-api refuses anything over 120 s. */
export const PRESENCE_TTL_SECS = 60;
const DOMAIN = 'allternit.presence.v1';

export type PresenceResult =
  | { ok: true; method: 'touch-id' | 'windows-hello' }
  /** OS host: `osProof` is the authority's osp1 person proof (main only, never sent to a renderer). */
  | { ok: true; method: 'os-passcode'; osProof: string }
  | { ok: false; reason: 'unavailable' | 'cancelled' | 'busy'; detail: string };

/** Separates the presence proof and the osp1 person proof in the header (allternit-api os_person::SEPARATOR). */
export const OS_PERSON_PROOF_SEPARATOR = '~';

/** The header value for `proof` after `result`: in OS host the osp1 proof is appended. */
export function withOsPersonProof(proof: string, result: PresenceResult): string {
  return result.ok && result.method === 'os-passcode' ? `${proof}${OS_PERSON_PROOF_SEPARATOR}${result.osProof}` : proof;
}

/** `bound` (D10): ask the authority for an osp1 proof bound to this one action (`os.install:<disk>`). */
type OsPasscodePresence = (reason: string, bound?: string) => Promise<
  | { ok: true; proof: string }
  | { ok: false; reason: 'unavailable' | 'cancelled' | 'busy'; detail: string }
>;
let osPasscodePresence: OsPasscodePresence | null = null;

/** OS host: main registers the passcode presence check (os-accounts.ts presence()). */
export function setOsPasscodePresence(fn: OsPasscodePresence | null): void {
  osPasscodePresence = fn;
}

/** `v1.<expires>.<hex HMAC-SHA256>` bound to one approval request. */
export function mintPresenceProof(secret: string, requestId: string, expiresUnix: number): string {
  const mac = crypto
    .createHmac('sha256', Buffer.from(secret, 'utf8'))
    .update(`${DOMAIN}\n${requestId}\napprove\n${expiresUnix}`)
    .digest('hex');
  return `v1.${expiresUnix}.${mac}`;
}

/**
 * The approval request id when this is an APPROVE sent to the kernel's resolve
 * route, else null (deny, other routes, unreadable bodies are not gated here;
 * allternit-api refuses a Desktop approve that arrives without a proof).
 */
export function kernelApproveRequestId(method: string, pathname: string, body: ArrayBuffer | undefined): string | null {
  if (method.toUpperCase() !== 'POST' || pathname !== KERNEL_RESOLVE_PATH || !body) return null;
  try {
    const parsed = JSON.parse(Buffer.from(body).toString('utf8')) as { request_id?: unknown; decision?: unknown };
    return parsed.decision === 'approve' && typeof parsed.request_id === 'string' && parsed.request_id.length > 0
      ? parsed.request_id
      : null;
  } catch {
    return null;
  }
}

const WINDOWS_HELLO_AVAILABILITY = `
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation\`1' })[0]
function Await($op, $type) { $t = $asTask.MakeGenericMethod($type).Invoke($null, @($op)); $t.Wait() | Out-Null; $t.Result }
$v = [Windows.Security.Credentials.UI.UserConsentVerifier, Windows.Security.Credentials.UI, ContentType = WindowsRuntime]
$avail = Await ($v::CheckAvailabilityAsync()) ([Windows.Security.Credentials.UI.UserConsentVerifierAvailability])
if ("$avail" -ne 'Available') { Write-Output "unavailable:$avail"; exit 0 }
`;

/** Availability only: no prompt. */
const WINDOWS_HELLO_CHECK_SCRIPT = `${WINDOWS_HELLO_AVAILABILITY}Write-Output "available:$avail"
`;

const WINDOWS_HELLO_SCRIPT = `${WINDOWS_HELLO_AVAILABILITY}$r = Await ($v::RequestVerificationAsync($env:ALLTERNIT_PRESENCE_REASON)) ([Windows.Security.Credentials.UI.UserConsentVerificationResult])
Write-Output "result:$r"
`;

function windowsHello(reason: string): Promise<PresenceResult> {
  return new Promise((resolve) => {
    execFile(
      'powershell.exe',
      ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-Command', WINDOWS_HELLO_SCRIPT],
      { windowsHide: true, timeout: 120_000, env: { ...process.env, ALLTERNIT_PRESENCE_REASON: reason } },
      (error, stdout) => {
        const out = String(stdout ?? '').trim();
        if (out === 'result:Verified') return resolve({ ok: true, method: 'windows-hello' });
        if (out.startsWith('result:')) return resolve({ ok: false, reason: 'cancelled', detail: 'Windows Hello did not confirm it was you.' });
        resolve({
          ok: false,
          reason: 'unavailable',
          detail: error
            ? 'Windows Hello could not be started on this PC.'
            : 'Windows Hello is not set up on this PC.',
        });
      },
    );
  });
}

let inflight = false;

/** Ask the OS to confirm a person is here. One prompt at a time. */
export async function checkUserPresence(reason: string, bound?: string): Promise<PresenceResult> {
  if (inflight) return { ok: false, reason: 'busy', detail: 'Another approval is waiting for confirmation.' };
  inflight = true;
  try {
    if (isOsHost()) {
      if (!osPasscodePresence) return { ok: false, reason: 'unavailable', detail: 'Device accounts are not ready on this computer.' };
      const r = await osPasscodePresence(reason, bound);
      return r.ok ? { ok: true, method: 'os-passcode', osProof: r.proof } : r;
    }
    if (process.platform === 'darwin') {
      const { systemPreferences } = await import('electron');
      if (!systemPreferences.canPromptTouchID()) {
        return { ok: false, reason: 'unavailable', detail: 'Touch ID is not available on this Mac.' };
      }
      try {
        await systemPreferences.promptTouchID(reason);
        return { ok: true, method: 'touch-id' };
      } catch {
        return { ok: false, reason: 'cancelled', detail: 'Touch ID did not confirm it was you.' };
      }
    }
    if (process.platform === 'win32') return await windowsHello(reason);
    return { ok: false, reason: 'unavailable', detail: 'This computer has no Touch ID or Windows Hello.' };
  } finally {
    inflight = false;
  }
}

/** The refusal the window gets when presence fails (same envelope as allternit-api's kernel errors). */
export function presenceRefusal(result: Extract<PresenceResult, { ok: false }>): Response {
  const needs = isOsHost() ? 'your device passcode' : 'Touch ID or Windows Hello';
  const message = `${result.detail} Approving on Allternit Desktop needs ${needs}; you can approve from the Allternit web or phone app instead.`;
  return new Response(
    JSON.stringify({ ok: false, error: { code: 'forbidden_caller', message, presence: result.reason } }),
    { status: 403, headers: { 'Content-Type': 'application/json', 'Access-Control-Allow-Origin': '*' } },
  );
}

// ─── Autonomy level change (D2-15e) ──────────────────────────────────────────
// A person changing the kernel autonomy level from this window (PUT
// /api/v1/kernel/autonomy, allternit-api authority/autonomy.rs, D2-15d) gets
// the same OS presence check as an approve. Main mints a proof bound to the
// method, path and the NEW level, so a proof for "Balanced" cannot be replayed
// to set "Hands-off". The renderer's presence.confirm() result is never a
// proof: main always runs its own prompt here.
//
//   x-allternit-presence-proof: v1.<expires unix secs>.<hex HMAC-SHA256>
//   HMAC key  = the per-launch human-proof secret (same as approvals)
//   HMAC data = "allternit.presence.autonomy.v1\n<METHOD>\n<path>\n<level>\n<expires>"
//
// The separate domain keeps an autonomy proof from ever verifying as an
// approval proof and the other way round. Where no Touch ID / Hello exists the
// PUT goes on with no proof and allternit-api records "no proof" (D2-15d does
// not require it yet). A cancelled or busy prompt refuses the change.

export const KERNEL_AUTONOMY_PATH = '/api/v1/kernel/autonomy';
const AUTONOMY_DOMAIN = 'allternit.presence.autonomy.v1';

export const AUTONOMY_LEVELS = ['ask_first', 'ask_risky', 'full'] as const;
export type AutonomyLevel = (typeof AUTONOMY_LEVELS)[number];
/** The names the person sees (PLAN-D2 §2.5): Ask first / Balanced / Hands-off. */
export const AUTONOMY_LEVEL_LABELS: Record<AutonomyLevel, string> = {
  ask_first: 'Ask first',
  ask_risky: 'Balanced',
  full: 'Hands-off',
};

/**
 * `v1.<expires>.<hex HMAC-SHA256>` bound to one method + path + new autonomy
 * level, or (machine-control consent, D9) a `machine_control:<consent|revoke>:<machine_id>`
 * value in the level's place.
 */
export function mintAutonomyPresenceProof(
  secret: string,
  method: string,
  pathname: string,
  level: AutonomyLevel | string,
  expiresUnix: number,
): string {
  const mac = crypto
    .createHmac('sha256', Buffer.from(secret, 'utf8'))
    .update(`${AUTONOMY_DOMAIN}\n${method.toUpperCase()}\n${pathname}\n${level}\n${expiresUnix}`)
    .digest('hex');
  return `v1.${expiresUnix}.${mac}`;
}

/** The new level when this is a PUT to the kernel autonomy route with a known level, else null. */
export function kernelAutonomyPutLevel(method: string, pathname: string, body: ArrayBuffer | undefined): AutonomyLevel | null {
  if (method.toUpperCase() !== 'PUT' || pathname !== KERNEL_AUTONOMY_PATH || !body) return null;
  try {
    const parsed = JSON.parse(Buffer.from(body).toString('utf8')) as { level?: unknown; subject?: unknown };
    // allternit-api reads a level only with no subject or subject "autonomy_level" (machine_control is kernelMachineConsentPut).
    if (typeof parsed.subject === 'string' && parsed.subject !== 'autonomy_level') return null;
    return (AUTONOMY_LEVELS as readonly unknown[]).includes(parsed.level) ? (parsed.level as AutonomyLevel) : null;
  } catch {
    return null;
  }
}

// ─── Machine-control consent (PLAN-2026-12-19 D9, steps 126/131) ─────────────
// `PUT /api/v1/kernel/autonomy {subject:"machine_control", machine_id, run_mode}`
// gives AllternitOS control of a machine; `{..., event:"revoke"}` takes it back.
// allternit-api binds the presence proof to `machine_control:<consent|revoke>:<machine_id>`
// in place of the level (autonomy.rs machine_presence_bound), with the same
// domain, method and path. Same outcomes as a level change.

const MAX_MACHINE_ID = 200;

export interface MachineConsentChange {
  event: 'consent' | 'revoke';
  machineId: string;
  /** The value the presence proof is bound to. */
  bound: string;
}

/** The machine-control change when this is such a PUT on the autonomy route, else null. Same parse as allternit-api's put_machine. */
export function kernelMachineConsentPut(method: string, pathname: string, body: ArrayBuffer | undefined): MachineConsentChange | null {
  if (method.toUpperCase() !== 'PUT' || pathname !== KERNEL_AUTONOMY_PATH || !body) return null;
  try {
    const parsed = JSON.parse(Buffer.from(body).toString('utf8')) as { subject?: unknown; machine_id?: unknown; event?: unknown };
    if (parsed.subject !== 'machine_control' || typeof parsed.machine_id !== 'string') return null;
    const machineId = parsed.machine_id.trim();
    if (!machineId || machineId.length > MAX_MACHINE_ID) return null;
    const event = parsed.event === undefined || parsed.event === null || parsed.event === 'consent' ? 'consent' : parsed.event === 'revoke' ? 'revoke' : null;
    if (!event) return null;
    return { event, machineId, bound: `machine_control:${event}:${machineId}` };
  } catch {
    return null;
  }
}

/** OS prompt text for a machine-control consent or revoke. */
export function machineConsentPresenceReason(change: MachineConsentChange): string {
  return change.event === 'consent' ? 'give Allternit control of this computer' : 'take back Allternit\'s control of this computer';
}

/** OS prompt text ("Allternit is trying to …") naming the new level. */
export function autonomyPresenceReason(level: AutonomyLevel): string {
  return `set how much agents may do on their own to "${AUTONOMY_LEVEL_LABELS[level]}"`;
}

/**
 * The per-launch secret inside main's own human proof (`desktop:<secret>`,
 * backend-manager.ts getHumanProof), or null for anything else.
 */
export function presenceSecretFromHumanProof(humanProof: string | null): string | null {
  if (!humanProof || !humanProof.startsWith(DESKTOP_HUMAN_PROOF_PREFIX)) return null;
  const secret = humanProof.slice(DESKTOP_HUMAN_PROOF_PREFIX.length);
  return secret.length > 0 ? secret : null;
}
const DESKTOP_HUMAN_PROOF_PREFIX = 'desktop:';

export type AutonomyPresenceOutcome =
  /** Person confirmed: send this header value. */
  | { kind: 'proof'; proof: string; method: 'touch-id' | 'windows-hello' | 'os-passcode' }
  /** No Touch ID / Hello on this computer: send the PUT without a proof. */
  | { kind: 'no-proof'; detail: string }
  /** The prompt was cancelled or another one is open: do not send the PUT. */
  | { kind: 'refused'; result: Extract<PresenceResult, { ok: false }> };

/** Run main's own OS prompt for an autonomy change and mint the bound proof. */
export async function autonomyPresenceProof(input: {
  secret: string;
  method: string;
  pathname: string;
  level: AutonomyLevel;
  check?: (reason: string) => Promise<PresenceResult>;
  nowUnix?: () => number;
}): Promise<AutonomyPresenceOutcome> {
  return boundPresenceProof({ ...input, bound: input.level, reason: autonomyPresenceReason(input.level) });
}

/** Run main's own OS prompt for a machine-control consent or revoke and mint the bound proof. */
export async function machineConsentPresenceProof(input: {
  secret: string;
  method: string;
  pathname: string;
  change: MachineConsentChange;
  check?: (reason: string) => Promise<PresenceResult>;
  nowUnix?: () => number;
}): Promise<AutonomyPresenceOutcome> {
  return boundPresenceProof({ ...input, bound: input.change.bound, reason: machineConsentPresenceReason(input.change) });
}

async function boundPresenceProof(input: {
  secret: string;
  method: string;
  pathname: string;
  bound: string;
  reason: string;
  check?: (reason: string) => Promise<PresenceResult>;
  nowUnix?: () => number;
}): Promise<AutonomyPresenceOutcome> {
  const check = input.check ?? checkUserPresence;
  const result = await check(input.reason);
  if (!result.ok) {
    return result.reason === 'unavailable' ? { kind: 'no-proof', detail: result.detail } : { kind: 'refused', result };
  }
  const expires = (input.nowUnix ?? (() => Math.floor(Date.now() / 1000)))() + PRESENCE_TTL_SECS;
  const proof = mintAutonomyPresenceProof(input.secret, input.method, input.pathname, input.bound, expires);
  return { kind: 'proof', method: result.method, proof: withOsPersonProof(proof, result) };
}

// ─── AllternitOS install (PLAN-2026-12-19 D10, step 144a) ─────────────────────
// `POST /api/v1/os/install {target, passphrase}` from the person window erases a
// disk. OS host only: main asks for the device passcode, gets from the authority
// an osp1 proof bound to `os.install:<target>` (target = the BARE disk name from
// GET /api/v1/os/install/disks, e.g. "nvme0n1"; a "/dev/" prefix is stripped the
// way allternit-api target_name does), and sends
//
//   X-Allternit-Presence-Proof: v1.<expires>.<HMAC>~osp1.<account>.<iat>.<exp>.<nonce>.<sig>
//   HMAC data = "allternit.presence.autonomy.v1\nPOST\n/api/v1/os/install\nos.install:<target>\n<expires>"
//   osp1 signed message ends with "\nbound:os.install:<target>"
//
// allternit-api checks both halves against the same bound string, then hands the
// osp1 half to PID 1, whose installer asks os/authority to admit it once.

export const OS_INSTALL_PATH = '/api/v1/os/install';
const OS_INSTALL_DISK_RE = /^[A-Za-z0-9_-]{1,64}$/;

/** The bound value for an install onto `target` (allternit-api install.rs presence_bound). */
export function osInstallBound(target: string): string {
  return `os.install:${target}`;
}

/** The bare disk name when this is the person's POST to the install route with a valid target, else null. */
export function osInstallTarget(method: string, pathname: string, body: ArrayBuffer | undefined): string | null {
  if (method.toUpperCase() !== 'POST' || pathname !== OS_INSTALL_PATH || !body) return null;
  try {
    const parsed = JSON.parse(Buffer.from(body).toString('utf8')) as { target?: unknown };
    if (typeof parsed.target !== 'string') return null;
    const t = parsed.target.trim();
    const name = t.startsWith('/dev/') ? t.slice('/dev/'.length) : t;
    return OS_INSTALL_DISK_RE.test(name) ? name : null;
  } catch {
    return null;
  }
}

/** Run the device passcode prompt for an install onto `target` and mint the bound header value. */
export async function osInstallPresenceProof(input: {
  secret: string;
  target: string;
  check?: (reason: string, bound?: string) => Promise<PresenceResult>;
  nowUnix?: () => number;
}): Promise<AutonomyPresenceOutcome> {
  const bound = osInstallBound(input.target);
  const check = input.check ?? checkUserPresence;
  const result = await check(`erase the disk ${input.target} and install AllternitOS on it`, bound);
  if (!result.ok) {
    return result.reason === 'unavailable' ? { kind: 'no-proof', detail: result.detail } : { kind: 'refused', result };
  }
  // Only the device passcode can vouch for an install (allternit-api refuses anything else).
  if (result.method !== 'os-passcode') return { kind: 'no-proof', detail: 'Installing needs the device passcode.' };
  const expires = (input.nowUnix ?? (() => Math.floor(Date.now() / 1000)))() + PRESENCE_TTL_SECS;
  const proof = mintAutonomyPresenceProof(input.secret, 'POST', OS_INSTALL_PATH, bound, expires);
  return { kind: 'proof', method: result.method, proof: withOsPersonProof(proof, result) };
}

// ─── AllternitOS software update (step 151a) ──────────────────────────────────
// `POST /api/v1/os/update/apply {version}` replaces the system in the inactive slot.
// Same shape as the install: the device passcode prompt, an osp1 proof bound to
// `os.update:<version>` (the release's integer version, decimal digits), and an HMAC half
// bound to method POST, path /api/v1/os/update/apply and the same value
// (allternit-api update.rs presence_bound).

export const OS_UPDATE_APPLY_PATH = '/api/v1/os/update/apply';
const OS_UPDATE_VERSION_RE = /^[0-9]{1,18}$/;

/** The bound value for an update to `version` (allternit-api update.rs presence_bound). */
export function osUpdateBound(version: string): string {
  return `os.update:${version}`;
}

/** The version (digits) when this is the person's POST to the apply route with a valid version, else null. */
export function osUpdateVersion(method: string, pathname: string, body: ArrayBuffer | undefined): string | null {
  if (method.toUpperCase() !== 'POST' || pathname !== OS_UPDATE_APPLY_PATH || !body) return null;
  try {
    const parsed = JSON.parse(Buffer.from(body).toString('utf8')) as { version?: unknown };
    const v = typeof parsed.version === 'number' && Number.isSafeInteger(parsed.version) && parsed.version > 0 ? String(parsed.version) : parsed.version;
    return typeof v === 'string' && OS_UPDATE_VERSION_RE.test(v) && Number(v) > 0 ? v : null;
  } catch {
    return null;
  }
}

/** Run the device passcode prompt for an update to `version` and mint the bound header value. */
export async function osUpdatePresenceProof(input: {
  secret: string;
  version: string;
  check?: (reason: string, bound?: string) => Promise<PresenceResult>;
  nowUnix?: () => number;
}): Promise<AutonomyPresenceOutcome> {
  const bound = osUpdateBound(input.version);
  const check = input.check ?? checkUserPresence;
  const result = await check(`update AllternitOS to version ${input.version}`, bound);
  if (!result.ok) {
    return result.reason === 'unavailable' ? { kind: 'no-proof', detail: result.detail } : { kind: 'refused', result };
  }
  if (result.method !== 'os-passcode') return { kind: 'no-proof', detail: 'Updating needs the device passcode.' };
  const expires = (input.nowUnix ?? (() => Math.floor(Date.now() / 1000)))() + PRESENCE_TTL_SECS;
  const proof = mintAutonomyPresenceProof(input.secret, 'POST', OS_UPDATE_APPLY_PATH, bound, expires);
  return { kind: 'proof', method: result.method, proof: withOsPersonProof(proof, result) };
}

/** The refusal the window gets when the person did not enter the passcode for an update. */
export function osUpdatePresenceRefusal(result: Extract<PresenceResult, { ok: false }>): Response {
  return new Response(
    JSON.stringify({
      ok: false,
      error: 'presence_not_confirmed',
      message: `${result.detail} Nothing was updated.`,
      presence: result.reason,
    }),
    { status: 403, headers: { 'Content-Type': 'application/json', 'Access-Control-Allow-Origin': '*' } },
  );
}

// ─── AllternitOS model pack (step 156a) ───────────────────────────────────────
// `POST /api/v1/os/pack/start {digest, optional?, accept_gated?}` downloads the model pack.
// Same shape as the update: the device passcode prompt, an osp1 proof bound to
// `os.pack.install:<digest>` (the manifest's sha256, 64 lowercase hex), and an HMAC half bound
// to method POST, path /api/v1/os/pack/start and the same value (allternit-api pack.rs
// presence_bound). Pause needs no proof.

export const OS_PACK_START_PATH = '/api/v1/os/pack/start';
const OS_PACK_DIGEST_RE = /^[0-9a-f]{64}$/;

/** The bound value for a pack install of manifest `digest` (allternit-api pack.rs presence_bound). */
export function osPackBound(digest: string): string {
  return `os.pack.install:${digest}`;
}

/** The digest when this is the person's POST to the start route with a valid digest, else null. */
export function osPackDigest(method: string, pathname: string, body: ArrayBuffer | undefined): string | null {
  if (method.toUpperCase() !== 'POST' || pathname !== OS_PACK_START_PATH || !body) return null;
  try {
    const parsed = JSON.parse(Buffer.from(body).toString('utf8')) as { digest?: unknown };
    return typeof parsed.digest === 'string' && OS_PACK_DIGEST_RE.test(parsed.digest) ? parsed.digest : null;
  } catch {
    return null;
  }
}

/** Run the device passcode prompt for a model pack install and mint the bound header value. */
export async function osPackPresenceProof(input: {
  secret: string;
  digest: string;
  check?: (reason: string, bound?: string) => Promise<PresenceResult>;
  nowUnix?: () => number;
}): Promise<AutonomyPresenceOutcome> {
  const bound = osPackBound(input.digest);
  const check = input.check ?? checkUserPresence;
  const result = await check('download the AllternitOS model pack', bound);
  if (!result.ok) {
    return result.reason === 'unavailable' ? { kind: 'no-proof', detail: result.detail } : { kind: 'refused', result };
  }
  if (result.method !== 'os-passcode') return { kind: 'no-proof', detail: 'Downloading the model pack needs the device passcode.' };
  const expires = (input.nowUnix ?? (() => Math.floor(Date.now() / 1000)))() + PRESENCE_TTL_SECS;
  const proof = mintAutonomyPresenceProof(input.secret, 'POST', OS_PACK_START_PATH, bound, expires);
  return { kind: 'proof', method: result.method, proof: withOsPersonProof(proof, result) };
}

/** The refusal the window gets when the person did not enter the passcode for a model pack download. */
export function osPackPresenceRefusal(result: Extract<PresenceResult, { ok: false }>): Response {
  return new Response(
    JSON.stringify({
      ok: false,
      error: 'presence_not_confirmed',
      message: `${result.detail} Nothing was downloaded.`,
      presence: result.reason,
    }),
    { status: 403, headers: { 'Content-Type': 'application/json', 'Access-Control-Allow-Origin': '*' } },
  );
}

/** The refusal the window gets when the person did not enter the passcode for an install. */
export function osInstallPresenceRefusal(result: Extract<PresenceResult, { ok: false }>): Response {
  return new Response(
    JSON.stringify({
      ok: false,
      error: 'presence_not_confirmed',
      message: `${result.detail} Nothing was installed.`,
      presence: result.reason,
    }),
    { status: 403, headers: { 'Content-Type': 'application/json', 'Access-Control-Allow-Origin': '*' } },
  );
}

/** The refusal the window gets when the person did not confirm an autonomy change (flat, like D2-15d's 403). */
export function autonomyPresenceRefusal(result: Extract<PresenceResult, { ok: false }>): Response {
  return new Response(
    JSON.stringify({
      ok: false,
      error: 'presence_not_confirmed',
      message: `${result.detail} The autonomy level was not changed.`,
      presence: result.reason,
    }),
    { status: 403, headers: { 'Content-Type': 'application/json', 'Access-Control-Allow-Origin': '*' } },
  );
}

// ─── Renderer presence bridge (D2-13a; preload `presenceAPI`) ─────────────────
// The renderer may ask whether Touch ID / Windows Hello exists and ask the OS
// to confirm a person is here (the Desktop lock card, D2-13c). It gets only
// {ok, method}: never a proof token. Proof minting (mintPresenceProof) and
// header injection (unified-main.ts protocol handler) stay main-only, and a
// renderer confirm() never unlocks a kernel approve by itself.
// The autonomy-change proof (D2-15e, above) is minted in the protocol handler
// too, with main's own prompt; it adds no IPC channel. Keep this surface narrow.

export const PRESENCE_IPC = {
  available: 'presence:available',
  confirm: 'presence:confirm',
  systemEvent: 'presence:system-event',
} as const;

export type PresenceMethod = 'touch-id' | 'windows-hello' | 'os-passcode' | 'none';

export type PresenceConfirmResult =
  | { ok: true; method: 'touch-id' | 'windows-hello' | 'os-passcode' }
  | { ok: false; reason: 'unavailable' | 'cancelled' | 'busy' | 'rate-limited' | 'refused'; detail: string };

/** At most this many OS prompts per window, so a page cannot spam Touch ID / Hello. */
export const PRESENCE_CONFIRM_LIMIT = 5;
export const PRESENCE_CONFIRM_WINDOW_MS = 60_000;
/** The reason is shown in the OS prompt ("Allternit is trying to <reason>"). */
export const PRESENCE_REASON_MAX = 120;
export const PRESENCE_DEFAULT_REASON = 'confirm it is you';
/** Windows availability runs PowerShell; cache it briefly. */
const WINDOWS_AVAILABILITY_TTL_MS = 30_000;

/** Plain one-line text for the OS prompt: no control characters, capped length. */
export function presenceReasonText(raw: unknown): string {
  if (typeof raw !== 'string') return PRESENCE_DEFAULT_REASON;
  // eslint-disable-next-line no-control-regex
  const text = raw.replace(/[\u0000-\u001f\u007f-\u009f\u2028\u2029]+/g, ' ').replace(/\s+/g, ' ').trim();
  if (!text) return PRESENCE_DEFAULT_REASON;
  return text.length > PRESENCE_REASON_MAX ? `${text.slice(0, PRESENCE_REASON_MAX - 1).trimEnd()}…` : text;
}

let windowsAvailability: { method: PresenceMethod; at: number } | null = null;

function windowsHelloAvailable(): Promise<PresenceMethod> {
  return new Promise((resolve) => {
    execFile(
      'powershell.exe',
      ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-Command', WINDOWS_HELLO_CHECK_SCRIPT],
      { windowsHide: true, timeout: 20_000 },
      (_error, stdout) => {
        resolve(String(stdout ?? '').trim() === 'available:Available' ? 'windows-hello' : 'none');
      },
    );
  });
}

/** What the OS can confirm presence with on this computer (the real platform check, no prompt). */
export async function presenceAvailability(now: number = Date.now()): Promise<PresenceMethod> {
  if (isOsHost()) return osPasscodePresence ? 'os-passcode' : 'none';
  if (process.platform === 'darwin') {
    const { systemPreferences } = await import('electron');
    return systemPreferences.canPromptTouchID() ? 'touch-id' : 'none';
  }
  if (process.platform === 'win32') {
    if (windowsAvailability && now - windowsAvailability.at < WINDOWS_AVAILABILITY_TTL_MS) return windowsAvailability.method;
    const method = await windowsHelloAvailable();
    windowsAvailability = { method, at: now };
    return method;
  }
  return 'none';
}

export interface PresenceBridge {
  available(): Promise<{ method: PresenceMethod }>;
  confirm(reason: unknown): Promise<PresenceConfirmResult>;
}

export function createPresenceBridge(deps: {
  check?: (reason: string) => Promise<PresenceResult>;
  availability?: (now: number) => Promise<PresenceMethod>;
  now?: () => number;
} = {}): PresenceBridge {
  const check = deps.check ?? checkUserPresence;
  const availability = deps.availability ?? presenceAvailability;
  const now = deps.now ?? Date.now;
  let prompts: number[] = [];
  return {
    available: async () => ({ method: await availability(now()) }),
    confirm: async (reason) => {
      const at = now();
      prompts = prompts.filter((t) => at - t < PRESENCE_CONFIRM_WINDOW_MS);
      if (prompts.length >= PRESENCE_CONFIRM_LIMIT) {
        return { ok: false, reason: 'rate-limited', detail: 'Too many confirmation requests. Wait a minute and try again.' };
      }
      prompts.push(at);
      const result = await check(presenceReasonText(reason));
      // Copy only the allowed fields so nothing else can reach the renderer.
      return result.ok
        ? { ok: true, method: result.method }
        : { ok: false, reason: result.reason, detail: result.detail };
    },
  };
}

type InvokeEventLike = { sender: unknown; senderFrame?: unknown };
type IpcHandleLike = { handle(channel: string, listener: (event: InvokeEventLike, ...args: unknown[]) => unknown): void };

/** Main-side handlers. Only the trusted app window may ask; others get "none" / refused and no prompt. */
export function registerPresenceIpc(
  ipc: IpcHandleLike,
  isTrustedSender: (event: InvokeEventLike) => boolean,
  bridge: PresenceBridge = createPresenceBridge(),
): void {
  ipc.handle(PRESENCE_IPC.available, async (event) => (isTrustedSender(event) ? bridge.available() : { method: 'none' }));
  ipc.handle(PRESENCE_IPC.confirm, async (event, reason) => (
    isTrustedSender(event)
      ? bridge.confirm(reason)
      : { ok: false, reason: 'refused', detail: 'This window cannot ask for confirmation.' }
  ));
}

export const PRESENCE_SYSTEM_EVENTS = ['lock-screen', 'unlock-screen', 'suspend', 'resume'] as const;
export type PresenceSystemEvent = { type: (typeof PRESENCE_SYSTEM_EVENTS)[number]; at: number };

/** Forward Electron powerMonitor lock/unlock/suspend/resume to the app window. Call once the app is ready. */
export function forwardPresenceSystemEvents(
  monitor: { on(event: string, listener: () => void): unknown },
  send: (event: PresenceSystemEvent) => void,
  now: () => number = Date.now,
): void {
  for (const type of PRESENCE_SYSTEM_EVENTS) monitor.on(type, () => send({ type, at: now() }));
}
