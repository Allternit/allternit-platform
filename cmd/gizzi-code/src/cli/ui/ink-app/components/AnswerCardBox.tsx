/**
 * The answer card in the terminal: a rounded box with the title, the template's
 * fields, table rows or chart bars, the answer line, and the actions as number
 * keys (`[1] Apply  [2] Later`, `[o] Open in Allternit`). No animation.
 *
 * Presses by action kind (CONTRACT 1):
 *   reply     the label becomes the next user turn (`onReply`)
 *   mutation  an inline "Allow? y/n" with the tool and args; y runs `onMutation`, n cancels
 *   inbox     later = snooze, dismiss = dismiss, through `onInbox`
 * With `interactive={false}` (a card inside the transcript) the keys are only listed:
 * the prompt owns the keyboard there, and `/inbox` is where the numbers work.
 */
import React from 'react';
import type { AnswerAction, AnswerEnvelope } from '@/runtime/integrations/artifacts/answer-contract';
import { Box, Text, useInput } from '../ink';
import { actionBarText, actionForKey, allowSummary, barLines, cardRows, DEFAULT_WEB_URL } from './answerCardModel';

export type AnswerCardHandlers = {
  /** A reply press: send this text as the next user turn. */
  onReply?: (text: string) => void;
  /** An allowed mutation. Resolve with a one-line result; reject with the failure. */
  onMutation?: (action: AnswerAction) => Promise<string | void>;
  /** An inbox press (later = snooze, dismiss = dismiss). Resolve with a one-line result. */
  onInbox?: (action: AnswerAction) => Promise<string | void>;
  /** Open the web URL in the browser. */
  onOpen?: (url: string) => void;
  /** Called once an action finished (done) so a list can move on. */
  onSettled?: (note: string) => void;
};

type Stage =
  | { kind: 'idle' }
  | { kind: 'confirm'; action: AnswerAction }
  | { kind: 'running' }
  | { kind: 'done'; note: string; failed?: boolean };

export function AnswerCardBox({ card, webUrl = DEFAULT_WEB_URL, interactive = true, barWidth = 24, ...handlers }: {
  card: AnswerEnvelope;
  webUrl?: string;
  interactive?: boolean;
  barWidth?: number;
} & AnswerCardHandlers): React.ReactNode {
  const [stage, setStage] = React.useState<Stage>({ kind: 'idle' });
  const rows = React.useMemo(() => cardRows(card), [card]);
  const actions = card.actions;
  const hasApp = !!card.app;
  const settle = (note: string, failed = false) => {
    setStage({ kind: 'done', note, failed });
    if (!failed) handlers.onSettled?.(note);
  };
  const run = (p: Promise<string | void> | undefined, fallback: string) => {
    setStage({ kind: 'running' });
    (p ?? Promise.resolve()).then(r => settle(r || fallback)).catch(e => settle(e instanceof Error ? e.message : String(e), true));
  };

  useInput((input) => {
    if (stage.kind === 'running') return;
    if (stage.kind === 'confirm') {
      if (input === 'y') run(handlers.onMutation?.(stage.action), 'Done.');
      else if (input === 'n' || input === 'N') setStage({ kind: 'idle' });
      return;
    }
    if (input === 'o' && hasApp) { handlers.onOpen?.(webUrl); return; }
    const action = actionForKey(actions, input);
    if (!action) return;
    if (action.kind === 'reply') { handlers.onReply?.(action.label); settle(`Sent: ${action.label}`); }
    else if (action.kind === 'mutation') setStage({ kind: 'confirm', action });
    else run(handlers.onInbox?.(action), action.role === 'dismiss' ? 'Dismissed.' : 'Snoozed.');
  }, { isActive: interactive && stage.kind !== 'done' });

  return <Box flexDirection="column" borderStyle="round" borderDimColor paddingX={1}>
      <Text bold>{card.title}</Text>
      {rows.map((r, i) => {
        if (r.kind === 'text') return <Text key={i}>{r.text}</Text>;
        if (r.kind === 'kv') return <Text key={i}><Text dimColor>{r.label}  </Text>{r.value}</Text>;
        if (r.kind === 'bars') return <Box key={i} flexDirection="column">{barLines(r.labels, r.values, barWidth).map((l, j) => <Text key={j}>{l}</Text>)}</Box>;
        return <Box key={i} flexDirection="column">
            <Text bold>{r.headers.join('  ')}</Text>
            {r.rows.map((row, j) => <Text key={j}>{row.join('  ')}</Text>)}
          </Box>;
      })}
      {card.answerLine ? <Box marginTop={1}><Text>{card.answerLine}</Text></Box> : null}
      {stage.kind === 'confirm' ? <Box marginTop={1} flexDirection="column">
          <Text color="warning">Allow? {allowSummary(stage.action)}</Text>
          <Text dimColor>[y] Allow  [n] Cancel</Text>
        </Box> : stage.kind === 'running' ? <Box marginTop={1}><Text dimColor>Working…</Text></Box> : stage.kind === 'done' ? <Box marginTop={1}>
          <Text color={stage.failed ? 'error' : 'success'}>{stage.note}</Text>
        </Box> : actions?.length || hasApp ? <Box marginTop={1}><Text>{actionBarText(actions, hasApp)}</Text></Box> : null}
    </Box>;
}
