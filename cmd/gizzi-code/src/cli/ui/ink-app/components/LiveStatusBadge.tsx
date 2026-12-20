import React, { useEffect, useState } from 'react';
import { Text } from '../ink';
import { listActiveRuns, liveStatusLine } from "../commands/live/live-run";

/**
 * Compact "Live: Gizzi working" line while an Allternit Live run is active;
 * renders nothing otherwise. Polls lightly and backs off when signed out or
 * the API has no Live routes.
 */
export function LiveStatusBadge(): React.ReactNode {
  const [text, setText] = useState<string | undefined>();
  useEffect(() => {
    let stopped = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const tick = async () => {
      let next = 5_000;
      try {
        setText(liveStatusLine(await listActiveRuns(3_000)));
      } catch {
        setText(undefined);
        next = 60_000;
      }
      if (!stopped) timer = setTimeout(tick, next);
    };
    void tick();
    return () => {
      stopped = true;
      if (timer) clearTimeout(timer);
    };
  }, []);
  return text ? <Text color="cyan" wrap="truncate">{text}</Text> : null;
}
