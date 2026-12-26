import test from 'node:test';
import assert from 'node:assert/strict';
import { sealPhoneSms } from '../src/phone-sms.ts';
import { PhoneSmsEnvelope } from '../../../surfaces/allternit-desktop/src/main/phone-sms-envelope.ts';

test('the SDK and Desktop agree on sealed SMS without exposing routing data', async () => {
  const desktop = new PhoneSmsEnvelope();
  const serial = 'link:example';
  const key = await desktop.publicKey();
  const request = await sealPhoneSms(key, serial, '+15550123456', 'Private message 🔑', 2);
  const {sealed} = request.arguments;
  assert.equal(JSON.stringify(request).includes('Private message'), false);
  const decoded = await desktop.open(serial, sealed);
  assert.equal(decoded.text, 'Private message 🔑');
  assert.equal(decoded.subscription_id, 2);
  assert.equal(decoded.to, '+15550123456');
  assert.deepEqual(await desktop.open(serial, sealed), decoded);
  await assert.rejects(desktop.open('link:other', sealed));
  await assert.rejects(new PhoneSmsEnvelope().open(serial, sealed));
  const fields = sealed.split('.');
  fields[3] = (fields[3][0] === 'a' ? 'b' : 'a') + fields[3].slice(1);
  await assert.rejects(desktop.open(serial, fields.join('.')));
});

import { AllternitPlatform, APIError } from '../src/index.ts';

test('the SDK exposes the hold and reuses the sealed request on an explicit retry', async () => {
  const requests: any[] = [];
  const client = new AllternitPlatform({
    apiKey: 'fake',
    fetch: async (_url, init) => {
      requests.push(JSON.parse(String(init?.body)));
      if (requests.length === 1) return Response.json({error:{code:'approval_required'},approval_id:'hold-1'}, {status:409});
      return Response.json({ok:true,status:'submitted'});
    },
  });
  const request = {name:'phone.sms.send', arguments:{sealed:'test-envelope'}};
  await assert.rejects(client.phones.callTool('link:test', request),
    (e: unknown) => e instanceof APIError && e.approvalId === 'hold-1' && e.status === 409);
  await client.phones.callTool('link:test', {...request, hold_id:'hold-1'});
  assert.deepEqual(requests, [request, {...request, hold_id:'hold-1'}]);
});
