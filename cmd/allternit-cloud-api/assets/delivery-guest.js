'use strict';
// Injected only into the standalone hosted guest page. Never send a fragment to
// an MCP host, a third-party map, local storage, or a server URL.
const deliveryGuest = (() => {
    // The fragment is a random 128-bit wrapping key. Only the browser opens
    // this envelope. Both addresses use the same revocable server grant.
    async function credentials() {
        if (window !== window.top || location.protocol !== 'https:') return null;
        const fragment = location.hash.slice(1);
        if (location.origin === 'https://xpressmen.allternitusercontent.com' && location.pathname === '/') {
            if (!/^[a-zA-Z0-9_-]{21}[AQgw]$/.test(fragment)) return null;
            const bytes = value => Uint8Array.from(atob(value), c => c.charCodeAt(0));
            const packed = bytes('bP6s7XcXgbLodSNGvGgHxV5jya+7WACd54Arqjwqt9xhNBevxeXiH7re2dBhRFL7sb6JSC0r8L2BOU2txABO6uwFl9B4cFfHXWakzgtZPx9kQBo42bRYcc6hfG921pY6NdIMxMyBmWLNR1M4Y0eQjMw3qpl2wZyNKJf0ctFYzSkjEw==');
            const raw = bytes(fragment.replace(/-/g,'+').replace(/_/g,'/') + '==');
            const secret = await crypto.subtle.importKey('raw',raw,'AES-GCM',false,['decrypt']);
            const plain = await crypto.subtle.decrypt({name:'AES-GCM',iv:packed.slice(0,12)},secret,packed.slice(12));
            const [crew,key] = new TextDecoder().decode(plain).split(':');
            return {crew,key};
        }
        if (/^crew-[a-f0-9]{32}\.allternitusercontent\.com$/.test(location.hostname)
            && location.pathname === '/guest' && /^[a-f0-9]{64}$/.test(fragment))
            return {crew:location.hostname.split('.')[0],key:fragment};
        return null;
    }
    const grant = credentials().catch(() => null);
    let chatUrl;
    const member = document.getElementById('switch');
    member.textContent = 'Allternit Chat';
    member.title = 'Open chat in your signed-in crew workspace';
    member.disabled = true;
    member.addEventListener('click', e => {
        e.stopImmediatePropagation();
        if (chatUrl) window.open(chatUrl, '_blank', 'noopener,noreferrer');
    }, true);
    document.title = 'Xpress Men · Shared deliveries';
    return async (method, params) => {
        const access = await grant;
        if (!access) throw Error('Open the complete guest link, including the code after #.');
        const {crew,key} = access;
        chatUrl = 'https://ai.allternit.com/app/' + crew + '?chat=1';
        member.disabled = false;
        if (method === 'ui/initialize' || method === 'ui/update-model-context') return {};
        if (method === 'ui/open-link') {
            const link = new URL(params.url);
            if (!['https://www.google.com/maps/dir/', 'https://maps.apple.com/directions'].some(prefix => link.href.startsWith(prefix)))
                throw Error('Only route links can open here.');
            window.open(link.href, '_blank', 'noopener,noreferrer');
            return {};
        }
        if (method !== 'tools/call') throw Error('Sign in to use this action.');
        const response = await fetch('/guest', {
            method: 'POST', credentials: 'omit', cache: 'no-store', redirect: 'error',
            headers: {'X-Crew':crew, 'Content-Type':'application/json', Authorization:'Bearer ' + key},
            body: JSON.stringify(params)
        });
        if ([403,404,410].includes(response.status)) {
            document.querySelectorAll('dialog[open]').forEach(d => d.close());
            document.getElementById('main').replaceChildren();
            throw Error('Access unavailable. Check the full guest link or sign in as a crew member.');
        }
        if (!response.ok) throw Error('Could not load deliveries. Check your connection and retry.');
        return response.json();
    };
})();
