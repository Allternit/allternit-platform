import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { runInNewContext } from 'node:vm';

function guest(url) {
    const member = {addEventListener(_, listener) { this.click = listener; }};
    const window = {open(...args){ this.opened = args; }};
    window.top = window;
    const source = readFileSync(new URL('delivery-guest.js', import.meta.url), 'utf8');
    const rpc = runInNewContext(source + '\ndeliveryGuest', {
        window,document:{getElementById:()=>member},location:new URL(url),crypto,TextDecoder,atob,
    });
    return {rpc,member,window};
}
test('member chat opens on Allternit without guest credentials',async()=>{
    const slug = 'crew-' + 'a'.repeat(32);
    const {rpc,member,window} = guest('https://' + slug + '.allternitusercontent.com/guest?unexpected=1#'+'1'.repeat(64));
    await rpc('ui/initialize');
    member.click({stopImmediatePropagation(){}});
    assert.deepEqual(window.opened,['https://ai.allternit.com/app/'+slug+'?chat=1','_blank','noopener,noreferrer']);
});
test('missing or incorrect shortcut keys cannot unlock a guest session',async()=>{
    for (const key of ['', 'bad', 'A'.repeat(22)]) {
        const {rpc,member} = guest('https://xpressmen.allternitusercontent.com/#'+key);
        await assert.rejects(rpc('ui/initialize'),/complete guest link/);
        assert.equal(member.disabled,true);
    }
});
