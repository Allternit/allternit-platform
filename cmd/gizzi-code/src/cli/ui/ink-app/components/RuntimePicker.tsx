/**
 * `/runtime` picker (Harness & Bots 2.0, plan D7 / step 9).
 *
 * Two layers in the terminal's shape: first Runtime (how it works: the
 * registry's `runtimes[]`, grouped by category, "More" ones behind a row),
 * then Brain (how it thinks: the shared model list, only brains the runtime
 * may run (registry `allowed`: fits + plan rule), each with its access badge).
 * Picking a runtime that can't run the current brain switches the brain to
 * the first allowed one and says so in
 * one line. A Connected bot shows both layers locked: "Run by <Vendor>".
 *
 * The compatibility rule, the auto-switch and the record write all come from
 * `gizzi agents bot edit --runtime/--brain` (cli/commands/bot.ts), so the TUI
 * and the CLI can't drift.
 */
import figures from 'figures';
import * as React from 'react';
import { useEffect, useMemo, useState } from 'react';
import { useRegisterOverlay } from '../context/overlayContext.js';
import { Box, Text, useInput } from '../ink';
import { getModelListSections, refreshModelListSections, type ModelListSection } from '../utils/model/modelOptions';
import { visibleWindow } from '../utils/model/modelPickerModel';
import { Pane } from './design-system/Pane';
import {
  getRuntime,
  type AccessKind,
  type RuntimeChoice,
  type RuntimeEntry,
} from '@/runtime/providers/discovery/runtime-registry';
import {
  buildChoiceRows,
  choiceForRuntime,
  choiceStatus,
  connectedPlansOf,
  currentChoices,
  detectCliStates,
  detectCloudSignedIn,
  sectionsForChoice,
  type ChoiceRow,
  type CliState,
} from './runtime-rows';

export type RuntimePick = {
  runtime: RuntimeEntry;
  /** provider/model */
  brain: string;
  /** The one-line auto-switch note, when the brain changed to fit the runtime. */
  note?: string;
};

export type Props = {
  /** Runtime id the session or bot runs on now. */
  initialRuntime: string;
  /** Runtime to focus first (`/runtime <id>`); defaults to the current one. */
  focusRuntime?: string;
  /** provider/model the session or bot thinks with now, if known. */
  initialBrain: string | null;
  /** Who the sentence talks about: the bot's name, or "This session". */
  subject: string;
  /**
   * The auto-switch rule for a runtime pick (bot.ts applyRuntimeBrain):
   * returns the brain to focus and the note, or throws with a message.
   */
  planRuntime: (runtime: RuntimeEntry) => { brain: string | null; note?: string };
  onSelect: (pick: RuntimePick) => void;
  onCancel: () => void;
};

const ROW_WINDOW = 12;

/** Section kind of the shared model list → access badge. */
const ACCESS_OF_KIND: Record<string, AccessKind> = {
  cloud: 'credits',
  subscription: 'plan',
  api: 'key',
  local: 'local',
};
const ACCESS_LABEL: Record<AccessKind, string> = { plan: 'plan', key: 'key', local: 'local', credits: 'credits' };
const ACCESS_VIA: Record<AccessKind, string> = {
  plan: 'on your plan',
  key: 'with your API key',
  local: 'on this computer',
  credits: 'on Allternit credits',
};

type RuntimeRow = ChoiceRow;

type BrainRow =
  | { kind: 'header'; key: string; title: string }
  | {
      kind: 'brain';
      key: string;
      ref: string;
      name: string;
      providerName: string;
      access?: AccessKind;
      signedIn?: boolean;
    };

/** "Any brain", or "Anthropic models" for a runtime that runs one vendor's models. */
function brainsShort(r: RuntimeEntry): string {
  if (r.brains === 'any') return 'any brain';
  return `${r.brains.map((b) => b.charAt(0).toUpperCase() + b.slice(1)).join(' or ')} models`;
}

function matches(query: string, hay: Array<string | undefined>): boolean {
  return !query || hay.filter(Boolean).join(' ').toLowerCase().includes(query.toLowerCase());
}

export function RuntimePicker({ initialRuntime, focusRuntime, initialBrain, subject, planRuntime, onSelect, onCancel }: Props) {
  const [layer, setLayer] = useState<'runtime' | 'brain'>('runtime');
  const [filter, setFilter] = useState('');
  const choices = useMemo(() => currentChoices(), []);
  const startChoice = choiceForRuntime(focusRuntime ?? initialRuntime, choices) ?? choices[0];
  const [showMore, setShowMore] = useState(false);
  const [runtimeFocus, setRuntimeFocus] = useState<string>(startChoice?.id ?? 'cloud');
  const [choice, setChoice] = useState<RuntimeChoice | undefined>(() => choiceForRuntime(initialRuntime, choices));
  const [runtime, setRuntime] = useState<RuntimeEntry | undefined>(getRuntime(initialRuntime));
  const [brainFocus, setBrainFocus] = useState<string | null>(initialBrain);
  // The brain the runtime pick settled on (current, or auto-switched).
  const [plannedBrain, setPlannedBrain] = useState<string | null>(initialBrain);
  const [note, setNote] = useState<string>();
  const [error, setError] = useState<string>();
  const [cliStates, setCliStates] = useState<Record<string, CliState>>({});
  const [cloudSignedIn, setCloudSignedIn] = useState(false);
  const [sections, setSections] = useState<ModelListSection[]>(() => getModelListSections());
  const [loading, setLoading] = useState(true);

  // This computer's CLI install + sign-in state and Cloud sign-in; never blocks rendering.
  useEffect(() => {
    let cancelled = false;
    void detectCliStates(choices).then((res) => { if (!cancelled) setCliStates(res); }).catch(() => {});
    void detectCloudSignedIn().then((ok) => { if (!cancelled) setCloudSignedIn(ok); });
    return () => {
      cancelled = true;
    };
  }, [choices]);
  // The shared model list (the rows `gizzi models` and /model show).
  useEffect(() => {
    let cancelled = false;
    void refreshModelListSections().then((next) => {
      if (cancelled) return;
      setSections(next);
      setLoading(false);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  const choiceState = useMemo(
    () => ({ cloudSignedIn, connectedPlans: connectedPlansOf(sections), cli: cliStates }),
    [cloudSignedIn, sections, cliStates],
  );
  // "Ready" first; the rest sits under "Set up more" with its action. Typing a filter opens it.
  const runtimeRows = useMemo<RuntimeRow[]>(
    () => buildChoiceRows(choices, choiceState, { filter, showMore }),
    [choices, choiceState, filter, showMore],
  );

  const brainRows = useMemo<BrainRow[]>(() => {
    if (!runtime || !choice) return [];
    const rows: BrainRow[] = [];
    // Only this choice's brains: Cloud models, that plan's models, or that CLI's models.
    for (const section of sectionsForChoice(choice, sections)) {
      const access = ACCESS_OF_KIND[section.kind];
      const inSection: BrainRow[] = [];
      for (const provider of section.providers) {
        for (const m of provider.models) {
          if (m.hidden) continue;
          if (!matches(filter, [m.ref, m.name, provider.name])) continue;
          inSection.push({
            kind: 'brain',
            key: m.ref,
            ref: m.ref,
            name: m.name,
            providerName: provider.name,
            access,
            signedIn: provider.signedIn,
          });
        }
      }
      if (inSection.length === 0) continue;
      rows.push({ kind: 'header', key: `h:${section.kind}`, title: section.title }, ...inSection);
    }
    // The planned brain (current or auto-switched) always shows, even when the
    // shared list has not built it yet.
    if (plannedBrain && !filter && !rows.some((r) => r.kind === 'brain' && r.ref === plannedBrain)) {
      rows.push({ kind: 'header', key: 'h:other', title: 'Other' });
      rows.push({ kind: 'brain', key: plannedBrain, ref: plannedBrain, name: plannedBrain, providerName: plannedBrain.split('/')[0] ?? '' });
    }
    return rows;
  }, [runtime, choice, sections, filter, plannedBrain]);

  const rows: Array<RuntimeRow | BrainRow> = layer === 'runtime' ? runtimeRows : brainRows;
  const selectable = rows.filter((r) => r.kind !== 'header');
  const focusKey = layer === 'runtime' ? runtimeFocus : brainFocus;
  const focused = selectable.find((r) => r.key === focusKey) ?? selectable[0];
  const focusIndex = focused ? rows.indexOf(focused) : 0;
  const windowRows = visibleWindow(rows, Math.max(0, focusIndex), ROW_WINDOW);

  const setFocus = (key: string) => {
    if (layer === 'runtime') setRuntimeFocus(key);
    else setBrainFocus(key);
  };
  const moveFocus = (direction: 1 | -1) => {
    if (selectable.length === 0) return;
    const idx = focused ? selectable.indexOf(focused) : -1;
    setFocus(selectable[(idx + direction + selectable.length) % selectable.length]!.key);
  };

  const pickChoice = (c: RuntimeChoice) => {
    const status = choiceStatus(c, choiceState);
    if (!status.ready) {
      setError(
        status.action === 'Install' ? `${c.name} is not installed on this computer. Install it, then pick it again.`
        : status.action === 'Sign in' ? `${c.name} is not signed in. Sign in (gizzi login, or the CLI's own sign-in), then pick it again.`
        : status.action === 'Connect' ? `${c.name} is not connected. Run gizzi connect to add the plan.`
        : `Can't check ${c.name} on this computer. Try again.`,
      );
      return;
    }
    const r = getRuntime(c.runtime);
    if (!r) return setError(`Unknown runtime '${c.runtime}'.`);
    try {
      const plan = planRuntime(r);
      setRuntime(r);
      setChoice(c);
      setBrainFocus(plan.brain);
      setPlannedBrain(plan.brain);
      setNote(plan.note);
      setError(undefined);
      setFilter('');
      setLayer('brain');
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const confirm = () => {
    if (!focused) return;
    if (focused.kind === 'more') {
      setShowMore(true);
      return;
    }
    if (focused.kind === 'choice') {
      pickChoice(focused.choice);
      return;
    }
    if (focused.kind === 'brain' && runtime) {
      onSelect({ runtime, brain: focused.ref, note: focused.ref === plannedBrain ? note : undefined });
    }
  };

  useRegisterOverlay('runtime-picker', true);
  useInput((input, key) => {
    if (key.upArrow) return moveFocus(-1);
    if (key.downArrow) return moveFocus(1);
    if (key.return) return confirm();
    if (key.escape) {
      if (filter) setFilter('');
      else if (layer === 'brain') {
        setLayer('runtime');
        setNote(undefined);
      } else onCancel();
      return;
    }
    if (key.leftArrow && layer === 'brain' && !filter) {
      setLayer('runtime');
      setNote(undefined);
      return;
    }
    if (key.backspace || key.delete) return setFilter((prev) => prev.slice(0, -1));
    if (key.ctrl || key.meta || key.tab || key.leftArrow || key.rightArrow) return;
    if (input) setFilter((prev) => prev + input);
  });

  // Closed layers show as one line (the chip); the open layer shows its choices.
  const runtimeName = choice?.name ?? runtime?.name ?? choices.find((c) => c.id === runtimeFocus)?.name ?? runtimeFocus;
  const focusedBrain = focused && focused.kind === 'brain' ? focused : undefined;
  const chip = (label: string, value: string, hint: string, open: boolean) => (
    <Box>
      <Text color={open ? 'suggestion' : undefined} bold={open}>{open ? figures.pointer : figures.tick} {label}</Text>
      <Text dimColor={true}> · {hint}{open ? '' : ' · '}</Text>
      {!open && <Text>{value}</Text>}
    </Box>
  );

  const list = (
    <Box flexDirection="column" marginLeft={2} marginBottom={1}>
      {filter !== '' && <Text>Filter: <Text bold={true}>{filter}</Text></Text>}
      {layer === 'brain' && selectable.length === 0 && (
        <Text dimColor={true}>{loading ? 'Loading brains…' : filter ? `No brains match ${JSON.stringify(filter)}.` : `No ${runtime ? brainsShort(runtime) : 'brains'} yet. Run gizzi connect to add an account.`}</Text>
      )}
      {layer === 'runtime' && selectable.length === 0 && <Text dimColor={true}>No runtimes match {JSON.stringify(filter)}.</Text>}
      {windowRows.map((row) => {
        if (row.kind === 'header') return <Text key={row.key} bold={true}>{row.title}</Text>;
        const isFocused = row === focused;
        const pointer = isFocused ? figures.pointer : ' ';
        if (row.kind === 'more') {
          return <Text key={row.key} color={isFocused ? 'suggestion' : undefined}>{pointer} Set up more ({row.count}) <Text dimColor={true}>· Enter to show</Text></Text>;
        }
        if (row.kind === 'choice') {
          const c = row.choice;
          const current = c.id === choice?.id;
          return (
            <Box key={row.key}>
              <Text color={isFocused ? 'suggestion' : undefined} dimColor={!row.status.ready && !isFocused}>{pointer} {c.name}</Text>
              <Text dimColor={true}> [{row.tag}]{current ? ' · current' : ''}{row.status.ready ? '' : ` · ${row.status.action === 'Check' ? "Can't check" : row.status.action}`}</Text>
            </Box>
          );
        }
        return (
          <Box key={row.key}>
            <Text color={isFocused ? 'suggestion' : undefined} dimColor={row.signedIn === false && !isFocused}>{pointer} {row.name}</Text>
            <Text dimColor={true}> · {row.providerName}{row.ref === initialBrain ? ' · current' : ''}</Text>
            <Box flexGrow={1} />
            {row.access && <Text dimColor={!isFocused}>[{ACCESS_LABEL[row.access]}]</Text>}
          </Box>
        );
      })}
    </Box>
  );

  const brainLabel = focusedBrain?.name ?? brainFocus ?? initialBrain ?? 'its default brain';
  const via = focusedBrain?.access ? `, ${ACCESS_VIA[focusedBrain.access]}` : '';
  const sentence = `${subject} works with ${runtimeName} and thinks with ${brainLabel}${via}.`;

  return (
    <Pane color="permission">
      <Box flexDirection="column">
        <Box marginBottom={1} flexDirection="column">
          <Text color="remember" bold={true}>Runtime and brain</Text>
          <Text dimColor={true}>The runtime is how it works. The brain is how it thinks.</Text>
        </Box>
        {chip('Runtime', runtimeName, 'How it works', layer === 'runtime')}
        {layer === 'runtime' && list}
        {chip('Brain', layer === 'runtime' ? (initialBrain ?? 'default') : brainLabel, 'How it thinks', layer === 'brain')}
        {layer === 'brain' && list}
        {note && layer === 'brain' && <Box marginTop={1}><Text color="warning" wrap="wrap">{note}</Text></Box>}
        {error && <Box marginTop={1}><Text color="error" wrap="wrap">{error}</Text></Box>}
        <Box marginTop={1}><Text dimColor={true}>{sentence}</Text></Box>
        <Text dimColor={true}>
          ↑/↓ navigate · Enter {layer === 'runtime' ? 'choose runtime' : 'choose brain'} · type to filter · Esc {filter ? 'clear filter' : layer === 'brain' ? 'back to runtime' : 'cancel'}
        </Text>
      </Box>
    </Pane>
  );
}

/** A Connected bot: both layers locked to its vendor. */
export function RuntimeLocked({ botName, vendor, onDone }: { botName: string; vendor: string; onDone: () => void }) {
  useRegisterOverlay('runtime-picker', true);
  useInput((_input, key) => {
    if (key.escape || key.return) onDone();
  });
  return (
    <Pane color="permission">
      <Box flexDirection="column">
        <Box marginBottom={1}><Text color="remember" bold={true}>Runtime and brain</Text></Box>
        <Text>  Runtime <Text dimColor={true}>· How it works · </Text>Run by {vendor} <Text dimColor={true}>(locked)</Text></Text>
        <Text>  Brain <Text dimColor={true}>· How it thinks · </Text>Run by {vendor} <Text dimColor={true}>(locked)</Text></Text>
        <Box marginTop={1}><Text dimColor={true}>{botName} is run by {vendor}. Allternit shows its work and keeps the record.</Text></Box>
        <Text dimColor={true}>Enter or Esc to close</Text>
      </Box>
    </Pane>
  );
}
