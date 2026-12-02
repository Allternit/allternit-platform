/**
 * Number keys for the newest answer card in the transcript. Active only while the
 * prompt is empty, so typing is never captured. Render `TranscriptCardKeys` before
 * the prompt in the tree (its input listener must register first so a handled key
 * never reaches the prompt) and `TranscriptCardHint` where the hint should show.
 */
import React from 'react';
import type { AnswerAction } from '@/runtime/integrations/artifacts/answer-contract';
import { Box, Text, useInput } from '../ink';
import { allowSummary, cardHint, newestActionCard, transcriptKey } from './answerCardModel';
import { openBrowser } from '../utils/browser';

export function useNewestCard(messages: readonly any[]) {
  return React.useMemo(() => newestActionCard(messages), [messages]);
}

export function TranscriptCardKeys({ messages, getPrompt, submit, active, pending, setPending }: {
  messages: readonly any[];
  getPrompt: () => string;
  submit: (text: string) => void;
  active: boolean;
  pending: AnswerAction | undefined;
  setPending: (a: AnswerAction | undefined) => void;
}): null {
  const card = useNewestCard(messages);
  useInput((input, _key, event) => {
    const r = transcriptKey(card, input, getPrompt(), pending);
    if (r.kind === 'ignore') return;
    event.stopImmediatePropagation();
    setPending(undefined);
    if (r.kind === 'open') void openBrowser(r.url);
    else if (r.kind === 'submit') submit(r.text);
    else if (r.kind === 'confirm') setPending(r.action);
  }, { isActive: active && !!card });
  return null;
}

export function TranscriptCardHint({ messages, pending }: { messages: readonly any[]; pending: AnswerAction | undefined }): React.ReactNode {
  const card = useNewestCard(messages);
  if (pending) return <Box flexDirection="column"><Text color="warning">Allow? {allowSummary(pending)}</Text><Text dimColor>[y] Allow (asks permission next)  [n] Cancel</Text></Box>;
  const hint = cardHint(card);
  return hint ? <Text dimColor>{hint}</Text> : null;
}
