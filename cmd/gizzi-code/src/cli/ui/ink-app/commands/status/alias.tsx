import * as React from 'react';
import type { LocalJSXCommandCall } from '../../types/command';
import { StatusPanel } from './StatusPanel';
import type { StatusTab } from './tabs';

/** The call for a hidden alias that opens one /status tab. */
export function openStatusTab(tab: StatusTab): LocalJSXCommandCall {
  return async (onDone, context) => <StatusPanel onClose={onDone} context={context} defaultTab={tab} />;
}

export const statusTabCall = openStatusTab('Status');
export const usageTabCall: LocalJSXCommandCall = async (onDone, context, args) => {
  if (/^year(?:\s|$)/.test(args.trim())) {
    const { yearInReview } = await import('../../services/allternitAccount');
    onDone(await yearInReview(args), { display: 'system', shouldQuery: false });
    return null;
  }
  return openStatusTab('Usage')(onDone, context, args);
};
export const costTabCall = openStatusTab('Cost');
export const statsTabCall = openStatusTab('Stats');
