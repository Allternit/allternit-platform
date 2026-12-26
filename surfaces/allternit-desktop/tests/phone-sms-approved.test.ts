import { expect, it } from 'vitest';
import { PhoneToolRunner, type PhoneHoldNotice, type PhoneToolDeps } from '../src/main/phone-tools.js';
import { sealPhoneSms } from '../../../sdk/platform-ts/src/phone-sms.ts';

it('requires local review and a matching runtime hold, then submits a sealed text once', async () => {
  const serial = 'link:12345678-1234-4321-8765-123456789abc';
  const sent: string[] = [];
  const notices: PhoneHoldNotice[] = [];
  const runner = new PhoneToolRunner({
    onlineSerials: () => [], artemis: () => null,
    rates: {load: () => [], save: () => {}},
    links: () => ({
      canText: () => true, has: () => true, serials: () => [serial], linkedDevices: async () => [],
      sendSms: async (_serial: string, _to: string, text: string) => {
        sent.push(text);
        return {ok:true, status:'submitted'};
      },
    }),
    guard: () => ({
      check: async ({holdId}: {holdId?:string}) => holdId ?
        {decision:'allow', holdId} :
        {decision:'hold', approvalId:'h1', inboxId:'approval:h1', effect:'text', expiresAt:new Date(Date.now()+60000).toISOString()},
    }),
    onHold: (notice:PhoneHoldNotice) => notices.push(notice),
  } as unknown as PhoneToolDeps);
  const key = await runner.call('phone.sms.key', {serial});
  if (!key.ok) throw Error(key.message);
  const {name, arguments: args} = await sealPhoneSms(key.publicKey as JsonWebKey, serial, '+15550123456', 'Test message');
  const retry = () => runner.call(name, {serial, ...args, _hold:'h1'});
  expect(await runner.call(name, {serial, ...args})).toMatchObject({error:'approval_required'});
  expect(notices[0].summary).toContain('Test message');
  expect(await retry()).toMatchObject({error:'approval_denied'});
  expect(sent).toEqual([]);
  notices[0].onDesktopApproval!();
  expect(await retry()).toMatchObject({ok:true,status:'submitted'});
  expect((await retry()).ok).toBe(false);
  expect(sent).toEqual(['Test message']);
});
