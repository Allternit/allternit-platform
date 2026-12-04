import * as React from 'react';
import { useEffect, useState } from 'react';
import { Box, Text } from '../../ink';
import { useKeybinding } from '../../keybindings/useKeybinding';
import { useShortcutDisplay } from '../../keybindings/useShortcutDisplay';
import { enqueue } from '../../utils/messageQueueManager';
import { statusRow, watchLine, type StatusRow } from '@/runtime/services/mcp/events-view';
import type { Watch } from '@/runtime/services/mcp/events-listener';

const REFRESH_MS = 5_000;

/** The shape the row renders from. Exported so a test can render it without the runtime. */
export function EventsRowView({
  row,
  lines,
  open,
  shortcut,
}: {
  row: StatusRow | null;
  lines: { icon: string; text: string; bad: boolean }[];
  open: boolean;
  shortcut: string;
}): React.ReactNode {
  if (!row) return null;
  return <Box flexDirection="column" paddingX={2}>
      <Text wrap="truncate-end">
        <Text color="success">◉ {row.watching} watching</Text>
        {row.signIn > 0 ? <Text color="warning"> · {row.signIn} needs sign-in</Text> : null}
        <Text dimColor>{row.last ? ` · last: ${row.last}` : ''}   {shortcut} events</Text>
      </Text>
      {open ? lines.map((l, i) => <Text key={i} wrap="truncate-end" color={l.bad ? 'warning' : undefined}>
          {l.icon}  {l.text}
        </Text>) : null}
    </Box>;
}

/**
 * M9 = A: one status row under the prompt, hidden when nothing is watched.
 * Also owns the listener for the session: events from watched servers enter the
 * in-session queue, and the listener stops when the REPL unmounts.
 * ctrl+e is readline end-of-line in the prompt, so the list opens with ctrl+x e.
 */
export function EventsStatusRow(): React.ReactNode {
  const [watches, setWatches] = useState<Watch[]>([]);
  const [authNeeded, setAuthNeeded] = useState<ReadonlySet<string>>(new Set());
  const [open, setOpen] = useState(false);
  const shortcut = useShortcutDisplay('chat:eventsList', 'Chat', 'ctrl+x e');

  useEffect(() => {
    let alive = true;
    let timer: ReturnType<typeof setInterval> | undefined;
    (async () => {
      const { MCP } = await import('@/runtime/tools/mcp');
      const { defaultEventsFile, readWatches } = await import('@/runtime/services/mcp/events-listener');
      await MCP.startEventsListener(text => {
        enqueue({ value: text, mode: 'prompt' });
      }).catch(() => undefined);
      const file = await defaultEventsFile();
      const refresh = async () => {
        await MCP.syncEventsListener().catch(() => undefined);
        const [next, statuses] = await Promise.all([readWatches(file), MCP.status().catch(() => ({}) as Record<string, { status: string }>)]);
        if (!alive) return;
        setWatches(next);
        setAuthNeeded(new Set(Object.entries(statuses).filter(([, s]) => s.status === 'needs_auth').map(([name]) => name)));
      };
      await refresh();
      timer = setInterval(() => void refresh(), REFRESH_MS);
    })();
    return () => {
      alive = false;
      if (timer) clearInterval(timer);
      void import('@/runtime/tools/mcp').then(({ MCP }) => MCP.stopEventsListener());
    };
  }, []);

  useKeybinding('chat:eventsList', () => {
    setOpen(o => !o);
  }, {
    context: 'Chat',
    isActive: watches.length > 0
  });

  const row = statusRow(watches, authNeeded, Date.now());
  const lines = watches.map(w => {
    const l = watchLine(w, authNeeded);
    return { ...l, bad: l.icon === '⚠' };
  });
  return <EventsRowView row={row} lines={lines} open={open && !!row} shortcut={shortcut} />;
}
