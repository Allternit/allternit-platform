import { SPEECH } from '@/lib/speech/catalog';
import { InterpretAgencyPanel } from './InterpretAgencyPanel';
import React, { useEffect, useState } from 'react';
import { ListPage, StatCard, QUIET_BUTTON_CLASS, SETTINGS_SELECT_CLASS } from '@/components/console-ui';
import { usePlatformAuth } from '@/lib/platform-auth-client';
import {
  getInterpretCapabilities, getInterpretUsage, interpretError, LANGUAGES, LIMITS,
  OPERATIONS, reasonText, STATUS_LABELS, directionStatus,
  type Capabilities, type Capability, type Usage,
} from '@/lib/interpret';

const PANEL = 'rounded-xl border border-solid border-[var(--border-subtle)] bg-[var(--bg-secondary)] p-4';
const MUTED = 'text-[13px] text-[var(--text-secondary)]';
const FOCUS = 'focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--accent-primary)]';
type Resource<T> = { data: T | null; error: string | null };
const empty = { data: null, error: null };
const languageName = (id: string) => LANGUAGES.find(([code]) => code === id)?.[1] ?? id;
const minutes = (ms: number) => `${(ms / 60000).toLocaleString(undefined, { maximumFractionDigits: 2 })} min`;
const megabytes = (bytes: number) => `${(bytes / 1048576).toLocaleString(undefined, { maximumFractionDigits: 2 })} MB`;

function CapabilityStatus({ capability }: { capability: Capability }) {
  return <div className="space-y-1 text-[12px]">
    <span className={capability.state === 'ready' ? 'font-medium text-[var(--status-success)]' : 'font-medium text-[var(--text-primary)]'}>
      {STATUS_LABELS[capability.state]}
    </span>
    {capability.reason && <div>{reasonText(capability.reason)}</div>}
  </div>;
}

function UsagePanel({ usage, fallback }: { usage: Usage; fallback: boolean }) {
  return <section className={PANEL} aria-labelledby="interpret-usage-title">
    <h2 id="interpret-usage-title" className="m-0 text-[16px] font-semibold">Account allowance</h2>
    {fallback && <p className={MUTED}>Showing allowance from the service status check. The latest allowance check could not be loaded.</p>}
    {usage.grantLabel==='internal-demo-unreviewed-2026-12' && <p role="status">Unreviewed demo</p>}
    <p className={MUTED}>Account access: <strong>{usage.allowed ? 'Ready' : 'Unavailable'}</strong>.</p>
    {usage.reason && <p className={MUTED}>{reasonText(usage.reason)}</p>}
    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-4">
      <StatCard label="Listening time remaining" value={minutes(usage.remainingInputMs)} />
      <StatCard label="Spoken output remaining" value={minutes(usage.remainingOutputMs)} />
      <StatCard label="Turns remaining" value={usage.remainingTurns.toLocaleString()} />
      <StatCard label="Spend allowance remaining" value={`$${(usage.remainingSpendMicrousd / 1000000).toFixed(6)}`} hint="USD · allowance, not a wallet balance or price" />
    </div>
    <p className={MUTED}>Current period ends: <time dateTime={usage.periodEndsAt}>{new Date(usage.periodEndsAt).toLocaleString(undefined, { timeZone: 'UTC', timeZoneName: 'short' })}</time>.</p>
    <p className={MUTED}>These totals cover your sessions on all devices, including both people when you own a two-person session.</p>
  </section>;
}

function MediaLimits({ limits }: { limits: Capabilities['limits'] }) {
  const entries = [
    ['Photo size', megabytes(limits.imageBytes)],
    ['Photo longest edge', `${limits.imageLongEdgePx.toLocaleString()} pixels`],
    ['Video size', megabytes(limits.videoBytes)],
    ['Video length', minutes(limits.videoDurationMs)],
    ['Audio clip size', megabytes(limits.audioBytes)],
    ['Spoken input per turn', `${limits.utteranceMs / 1000} seconds`],
    ['Text input per turn', `${limits.textChars.toLocaleString()} characters`],
    ['Attachments per session', limits.contextsPerSession.toLocaleString()],
    ['Attachments per turn', limits.contextsPerTurn.toLocaleString()],
    ['Active sessions', limits.activeSessionsPerOwner.toLocaleString()],
    ['Session retention', `${limits.sessionRetentionDays} days`],
    ['Original audio retention', `${limits.rawAudioRetentionHours} hours`],
  ];
  return <section className={PANEL}>
    <h2 className="m-0 text-[16px] font-semibold">Media limits and retention</h2>
    <p className={MUTED}>These limits are set by the service. Settings are centrally managed.</p>
    <dl className="grid grid-cols-1 gap-3 text-[13px] sm:grid-cols-2 xl:grid-cols-3">
      {entries.map(([label, value]) => <div key={label}><dt className="text-[var(--text-secondary)]">{label}</dt><dd className="m-0 font-medium">{value}</dd></div>)}
    </dl>
  </section>;
}

function TechnicalCapability({ capability }: { capability: Capability }) {
  return <span className="break-words">State: {capability.state}; provider: {capability.provider ?? 'not reported'}; reason: {capability.reason ?? 'not reported'}; validation: {capability.validationId ?? 'not reported'}</span>;
}

function TechnicalDetails({ caps, usage }: { caps: Capabilities | null; usage?: Usage }) {
  return <details className={PANEL}>
    <summary className={`cursor-pointer text-[14px] font-semibold ${FOCUS}`}>Technical details</summary>
    <div className={`mt-3 space-y-3 break-words ${MUTED}`}>
      {usage && <p>Account policy version: {usage.policyVersion}. Account reason: {usage.reason ?? 'not reported'}.</p>}
      {caps && <>
        <p>Contract version: {caps.version}. Capability revision: {caps.revision}. Capability snapshot policy version: {caps.usage.policyVersion}. Snapshot account reason: {caps.usage.reason ?? 'not reported'}.</p>
        <ul className="space-y-2 pl-5">{LANGUAGES.flatMap(([language, name]) => OPERATIONS.map(([operation, label]) => <li key={`${language}-${operation}`}>
          {name} · {label}: <TechnicalCapability capability={caps.languages[language][operation]} />
        </li>))}</ul>
        <p>Two-person service: <TechnicalCapability capability={caps.twoPerson} /></p>
        <p>Human handoff: <TechnicalCapability capability={caps.humanHandoff} /></p>
        <p>Default speech locales: Arabic ar-SA; Spanish es-ES.</p>
        <h3 className="text-[14px] font-medium">All server limits (wire units)</h3>
        <dl className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-3">
          {(Object.keys(LIMITS) as Array<keyof typeof LIMITS>).map(key => <div key={key} className="min-w-0">
            <dt className="break-all">{key}</dt><dd className="m-0 font-medium">{caps.limits[key].toLocaleString()}</dd>
          </div>)}
        </dl>
      </>}
    </div>
  </details>;
}

function InterpretAccountPanel({orgId}:{orgId?:string|null}) {
  const [capabilities, setCapabilities] = useState<Resource<Capabilities>>(empty);
  const [usage, setUsage] = useState<Resource<Usage>>(empty);
  const [loading, setLoading] = useState(true);
  const [refresh, setRefresh] = useState(0);
  const [source, setSource] = useState('so');
  const [target, setTarget] = useState('en');

  useEffect(() => {
    let active = true;
    const controller = new AbortController();
    setLoading(true);
    setCapabilities(empty);
    setUsage(empty);
    // Each refresh owns both requests; cleanup cancels transport and isolates late results.
    void Promise.allSettled([getInterpretCapabilities(controller.signal), getInterpretUsage(controller.signal)]).then(([caps, totals]) => {
      if (!active || controller.signal.aborted) return;
      setCapabilities(caps.status === 'fulfilled' ? { data: caps.value, error: null } : { data: null, error: interpretError(caps.reason) });
      setUsage(totals.status === 'fulfilled' ? { data: totals.value, error: null } : { data: null, error: interpretError(totals.reason) });
      setLoading(false);
    });
    return () => { active = false; controller.abort(); };
  }, [refresh]);

  const caps = capabilities.data;
  const accountUsage = usage.data ?? caps?.usage;
  const sourceCaps = caps?.languages[source as keyof Capabilities['languages']];
  const targetCaps = caps?.languages[target as keyof Capabilities['languages']];
  const forwardStatus = sourceCaps && targetCaps ? directionStatus([sourceCaps.stt, targetCaps.text, targetCaps.tts]) : 'Checking';
  const reverseStatus = sourceCaps && targetCaps ? directionStatus([targetCaps.stt, sourceCaps.text, sourceCaps.tts]) : 'Checking';

  return <ListPage title={SPEECH.name} subtitle="Language availability, account allowance and connection readiness."
    filters={<button type="button" onClick={() => setRefresh(value => value + 1)} className={`${QUIET_BUTTON_CLASS} ${FOCUS}`}>{loading ? 'Restart status check' : 'Refresh status'}</button>}>
    <div className="space-y-4 text-[var(--text-primary)]" aria-busy={loading}>
      <section className={PANEL}>
        <h2 className="m-0 text-[16px] font-semibold">Your account</h2>
        <p className={MUTED}>This shows your own translation access and allowance. Selecting an organization does not show other members’ usage or change whose allowance you see.</p>
        <p className={MUTED}>Settings are centrally managed. You do not need to supply keys or choose a model.</p>
      </section>
      <div role="status" aria-live="polite" className={MUTED}>{loading ? 'Checking your account and service connection…' : 'Status check complete.'}</div>
      {capabilities.error && <p role="alert" className={MUTED}>Language availability: {capabilities.error}</p>}
      {usage.error && <p role="alert" className={MUTED}>Account allowance: {usage.error}</p>}
      {accountUsage && <UsagePanel usage={accountUsage} fallback={!usage.data} />}
      {caps && <>
        <section className={PANEL} aria-labelledby="interpret-directions-title">
          <h2 id="interpret-directions-title" className="m-0 text-[16px] font-semibold">Language availability</h2>
          <div className="my-3 flex flex-wrap gap-3">
            <label className={MUTED}>From <select value={source} onChange={event => setSource(event.target.value)} className={`${SETTINGS_SELECT_CLASS} ${FOCUS}`}>
              {LANGUAGES.map(([id, name]) => <option key={id} value={id}>{name}</option>)}
            </select></label>
            <label className={MUTED}>To <select value={target} onChange={event => setTarget(event.target.value)} className={`${SETTINGS_SELECT_CLASS} ${FOCUS}`}>
              {LANGUAGES.map(([id, name]) => <option key={id} value={id}>{name}</option>)}
            </select></label>
          </div>
          <p className={MUTED}>{languageName(source)} → {languageName(target)}: <strong>{forwardStatus}</strong>. {languageName(target)} → {languageName(source)}: <strong>{reverseStatus}</strong>.</p>
          <p className={MUTED}>These show spoken translation availability. Your account allowance and device audio must also be ready. Choosing languages here checks availability; it does not change your preferences or start a conversation.</p>
          <p className={MUTED}>Text and images may be available even when speech is unavailable. Unsupported languages never switch to English automatically.</p>
          <div className={`overflow-x-auto ${FOCUS}`} role="region" aria-label="Language availability table" tabIndex={0}>
            <table className="w-full min-w-[820px] border-collapse text-left text-[13px]">
              <caption className="py-2 text-left text-[var(--text-secondary)]">Available language features</caption>
              <thead><tr><th scope="col" className="p-2">Language</th>{OPERATIONS.map(([id, name]) => <th scope="col" className="p-2" key={id}>{name}</th>)}</tr></thead>
              <tbody>{LANGUAGES.map(([id, name]) => <tr key={id} className="border-t border-solid border-[var(--border-subtle)]">
                <th scope="row" className="p-2 align-top">{name}</th>
                {OPERATIONS.map(([operation]) => <td key={operation} className="max-w-[230px] break-words p-2 align-top"><CapabilityStatus capability={caps.languages[id][operation]} /></td>)}
              </tr>)}</tbody>
            </table>
          </div>
        </section>
        <section className={PANEL}>
          <h2 className="m-0 text-[16px] font-semibold">Connection readiness</h2>
          <p className={MUTED}>Service status: loaded. This checks availability without starting an audio connection.</p>
          <div className="mt-3 grid gap-4 sm:grid-cols-2">
            <div><h3 className="text-[14px] font-medium">Two-person service</h3><CapabilityStatus capability={caps.twoPerson} /></div>
            <div><h3 className="text-[14px] font-medium">Human interpreter handoff</h3><CapabilityStatus capability={caps.humanHandoff} /></div>
          </div>
          <p className={MUTED}>Device audio: not checked here. Service availability does not verify continuous conversation or simultaneous listening and playback (duplex). Microphone access, playback and echo handling still need to be checked on the device you use.</p>
          <p className={MUTED}>This page does not record audio or connect you to a human interpreter.</p>
        </section>
        <MediaLimits limits={caps.limits} />
      </>}
      {orgId && <InterpretAgencyPanel key={orgId} orgId={orgId}/>}
      {(caps || accountUsage) && <TechnicalDetails caps={caps} usage={accountUsage} />}
    </div>
  </ListPage>;
}

export function InterpretPage() {
  const auth = usePlatformAuth();
  // Remount on identity/session/org change: abort old requests and discard their snapshots.
  return <InterpretAccountPanel key={`${auth.userId}:${auth.sessionId}:${auth.orgId}`} orgId={auth.orgId} />;
}
