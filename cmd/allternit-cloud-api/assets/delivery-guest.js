'use strict';
// Injected only into the standalone hosted guest page. Never send a fragment to
// an MCP host, a third-party map, local storage, or a server URL.
const deliveryGuest = (() => {
    const key = location.hash.slice(1);
    const valid = /^crew-[a-f0-9]{32}\.allternitusercontent\.com$/.test(location.hostname)
        && location.protocol === 'https:' && location.pathname === '/guest'
        && window === window.top && /^[a-f0-9]{64}$/.test(key);
    const member = document.getElementById('switch');
    member.textContent = 'Crew sign-in';
    member.addEventListener('click', e => {
        e.stopImmediatePropagation();
        location.assign('/');
    }, true);
    document.title = 'Xpress Men · Shared deliveries';
    return async (method, params) => {
        if (!valid) throw Error('Open the complete guest link, including the code after #.');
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
            headers: {'Content-Type':'application/json', Authorization:'Bearer ' + key},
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
