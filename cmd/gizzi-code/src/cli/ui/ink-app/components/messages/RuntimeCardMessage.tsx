import React from 'react';
import { Box, Text } from '../../ink';
import { fetchRuntimeCard, formatCollapsedRuntimeCard, formatRuntimeCard, type RuntimeCardPart, type RuntimeSessionItem, type RuntimeSessionRecord } from '../../services/mcp/appView';

type Props = { part: RuntimeCardPart; addMargin: boolean };

/**
 * The transcript card for a runtime session ("Claude Code · MCP App · live"):
 * header, last lines, keys. Built by appView's formatRuntimeCard, the same
 * block `/runtime` prints. An anchor older than the session's current one
 * draws as one collapsed line.
 */
export function RuntimeCardMessage({ part, addMargin }: Props) {
  const [data, setData] = React.useState<{ session: RuntimeSessionRecord; items: RuntimeSessionItem[] } | undefined>();
  const [done, setDone] = React.useState(false);
  React.useEffect(() => {
    let live = true;
    void fetchRuntimeCard(part.runtimeSessionId).then(r => {
      if (live) {
        setData(r);
        setDone(true);
      }
    });
    return () => {
      live = false;
    };
  }, [part.runtimeSessionId]);
  const text = !data
    ? done
      ? 'Runtime session · MCP App · unavailable'
      : 'Runtime session · MCP App · loading'
    : part.anchorSeq !== undefined && data.session.anchorSeq !== undefined && part.anchorSeq < data.session.anchorSeq
      ? formatCollapsedRuntimeCard(data.session.name, data.session.state)
      : formatRuntimeCard(data.session, data.items);
  return (
    <Box marginTop={addMargin ? 1 : 0} flexDirection="column">
      <Text dimColor={!data || text.endsWith('moved below')}>{text}</Text>
    </Box>
  );
}
