"""Bounded, operator-triggered DAT DOM intake. No network interception or AI parsing.

Only explicit table/grid columns are understood. Unknown page layouts fail closed.
Cookies stay in a dedicated on-device profile; they never enter SQLite or MCP.
"""
import os
import json
import re
import threading
from concurrent.futures import ThreadPoolExecutor
from datetime import timedelta
from decimal import Decimal, InvalidOperation
from pathlib import Path
from urllib.parse import urlparse

from .contracts import DatSnapshot, Evidence, ImportBatch, Observation, Shipment, Stop

# A versioned, conservative semantic grid contract, not a claim about untested DAT UI.
ALIASES = {
    'load id': 'id', 'load number': 'id', 'reference id': 'id',
    'origin': 'origin', 'pickup': 'origin', 'destination': 'destination', 'delivery': 'destination',
    'rate': 'rate', 'total rate': 'rate', 'equipment': 'equipment', 'company': 'broker', 'broker': 'broker',
}
SNAPSHOT = r"""() => {
 const visible = e => !!(e.getClientRects().length && getComputedStyle(e).visibility !== 'hidden');
 const challenge = [...document.querySelectorAll('iframe[title], [role=alert]')].some(e => visible(e) && /captcha|verify you are human|security challenge/i.test(e.title || e.textContent || ''));
 const password = [...document.querySelectorAll('input[type=password]')].some(visible);
 const accepted = new Set(__ALIASES__);
 const grids = [...document.querySelectorAll('[role=grid],table')].filter(visible).slice(0, 4);
 return {origin:location.origin, challenge, password, grids: grids.map(grid => {
   const heads = [...grid.querySelectorAll('[role=columnheader],thead th')].filter(visible).slice(0,30);
   const headers = heads.map((h,index) => ({index, key:h.getAttribute('col-id') || h.getAttribute('aria-colindex') || '', text:(h.innerText || '').trim().slice(0,80)})).filter(h=>accepted.has(h.text.toLowerCase().replace(/\s+/g,' ')));
   const rows = [...grid.querySelectorAll('[role=row],tbody tr')].filter(visible).filter(r=>r.querySelector('[role=gridcell],td'));
   return {headers:headers.map(({key,text})=>({key,text})), truncated:rows.length > 200, rows:rows.slice(0,200).map(row => {
     const cells=[...row.querySelectorAll('[role=gridcell],td')].filter(visible).slice(0,30);
     return headers.map(h=>{const c=h.key?cells.find(c=>(c.getAttribute('col-id') || c.getAttribute('aria-colindex') || '')===h.key):cells[h.index];return {key:c?h.key:'',text:c?(c.innerText || '').trim().slice(0,512):''};});
   })};
 })};
}""".replace("__ALIASES__", json.dumps(list(ALIASES)))


def parse_grid(snapshot, now, expiry):
    """All rows validate before ingest; malformed rows cannot imply an empty board."""
    if snapshot.get('challenge'):
        raise PermissionError('DAT requires human verification. Complete it in the dedicated browser; capture is paused.')
    if snapshot.get('password'):
        raise PermissionError('Sign in to DAT in the dedicated browser first.')
    supported = []
    for grid in snapshot.get('grids', []):
        headers = grid.get('headers', [])
        columns = [ALIASES.get(re.sub(r'\s+', ' ', h['text'].strip().lower())) for h in headers]
        if {'id', 'origin', 'destination'} <= set(columns):
            if any(columns.count(k) > 1 for k in ('id', 'origin', 'destination', 'rate')):
                raise ValueError('Ambiguous DAT grid columns. Intake stopped; adapter review required.')
            supported.append((grid, columns))
    if len(supported) != 1:
        raise ValueError('DAT layout is not supported: one visible grid with Load ID, Origin and Destination columns is required. No offers imported.')
    grid, columns = supported[0]
    if not grid.get('rows'):
        raise ValueError('No readable visible rows. This does not establish that DAT has no loads.')
    if len(grid['rows']) > 200:
        raise ValueError('DAT capture exceeds the visible-row limit.')
    observations, seen = [], set()
    headers = grid['headers']
    for cells in grid['rows']:
        if len(cells) != len(columns):
            raise ValueError('DAT row/column alignment changed. No offers imported.')
        # Match explicit grid column IDs when provided; never zip reordered cells.
        if any(h.get('key') for h in headers):
            keys = [h.get('key') for h in headers]
            by_key = {c.get('key'): c for c in cells}
            if not all(keys) or len(by_key) != len(keys) or set(by_key) != set(keys):
                raise ValueError('DAT column identifiers changed. No offers imported.')
            cells = [by_key[key] for key in keys]
        data = {col: cell['text'].strip() for col, cell in zip(columns, cells) if col}
        identifier = data['id']
        if not re.fullmatch(r'[A-Za-z0-9_.:@/-]{1,200}', identifier) or identifier in seen:
            raise ValueError('DAT load identifier is missing, duplicated or unsupported. No offers imported.')
        seen.add(identifier)
        if not data['origin'] or not data['destination']:
            raise ValueError('DAT route fields are missing. No offers imported.')
        rate = None
        if data.get('rate') and re.fullmatch(r'\$\s*(?:\d{1,3}(?:,\d{3})+|\d+)(?:\.\d{2})?', data['rate']):
            try:
                rate = int(Decimal(data['rate'].replace('$', '').replace(',', '').strip()) * 100)
            except InvalidOperation:
                pass
        reference = 'DAT One visible grid; adapter semantic-grid-v1; load ' + identifier
        observations.append(Observation(source='dat_one', external_id=identifier, observed_at=now,
            permitted_expiry=expiry, reference=reference, query_scope='operator-selected visible results only',
            availability='unknown', payload=Shipment(pickup=Stop(address=data['origin']),
                delivery=Stop(address=data['destination']), rate_cents=rate,
                rate_status='quoted' if rate is not None else 'unknown',
                broker=data.get('broker') or None, equipment=data.get('equipment') or None,
                evidence={'route': Evidence(reference=reference, confidence=1, status='extracted')})))
    return ImportBatch(method='dat_browser', completeness='truncated', observations=observations)


def ingest_snapshot(cache, snapshot):
    """Same permission and TTL contract for iPhone-native and desktop capture."""
    policy = cache.policies.get('dat_one')
    if not policy or 'dat_browser' not in policy.methods:
        raise PermissionError('DAT intake is not configured under a written-approval source policy.')
    snapshot = DatSnapshot.model_validate(snapshot)
    now = cache.clock()
    batch = parse_grid(snapshot.model_dump(), now, now + timedelta(seconds=min(300, policy.retention_seconds)))
    result = cache.ingest(batch)
    return dict(result=result, captured=len(batch.observations), completeness='truncated', observed_at=now.isoformat(),
                executable=False, message='Visible DAT rows captured. Unknown availability, cargo measurements and terms remain unverified.')


class DatSession:
    def __init__(self, cache, profile: Path):
        self.cache, self.profile = cache, Path(profile)
        self.pool = ThreadPoolExecutor(max_workers=1, thread_name_prefix='freight-dat')
        self._guard = threading.Lock()
        self.context = self.playwright = None
        self.state = 'closed'
        self.message = 'Open the dedicated browser, then sign in yourself.'
        self.last_capture = None

    def policy(self):
        policy = self.cache.policies.get('dat_one')
        if not policy or 'dat_browser' not in policy.methods or not policy.authorization_reference.strip():
            raise PermissionError('DAT automation is not configured. Add your written-approval reference to the local source policy.')
        return policy

    def status(self):
        policy = self.cache.policies.get('dat_one')
        with self._guard:
            return dict(configured=bool(policy and 'dat_browser' in policy.methods), state=self.state,
                        message=self.message, last_capture=self.last_capture,
                        adapter='semantic-grid-v1', live_account_verified=False,
                        automatic_search=False, booking=False)

    def _set(self, state, message):
        with self._guard:
            self.state, self.message = state, message

    def _run(self, action):
        self.policy()
        return self.pool.submit(action).result()

    def open(self):
        return self._run(self._open)

    def _open(self):
        if self.context:
            self._set('browser_open', 'Use the dedicated DAT browser to sign in and select your search. Then capture visible results.')
            return self.status()
        from playwright.sync_api import sync_playwright
        self.profile.mkdir(parents=True, exist_ok=True, mode=0o700)
        if os.name != 'nt':
            os.chmod(self.profile, 0o700)
        try:
            self.playwright = sync_playwright().start()
            self.context = self.playwright.chromium.launch_persistent_context(str(self.profile), channel='chrome',
                headless=False, args=['--disable-features=MacAppCodeSignClone'], accept_downloads=False)
            page = self.context.new_page()
            page.goto('https://one.dat.com/', wait_until='domcontentloaded', timeout=45000)
            self._set('awaiting_sign_in', 'Complete DAT sign-in and any challenges in this dedicated browser. Then open your load search and capture visible results.')
        except Exception:
            self._close()
            self._set('error', 'Could not open DAT. Install Google Chrome and check your connection. No credentials or offers were collected.')
            raise ValueError(self.message) from None
        return self.status()

    def capture(self):
        return self._run(self._capture)

    def _capture(self):
        if not self.context:
            raise ValueError('Open the dedicated DAT browser first.')
        try:
            pages = [p for p in self.context.pages if urlparse(p.url).hostname == 'one.dat.com' and urlparse(p.url).scheme == 'https']
            if len(pages) != 1:
                self._set('awaiting_sign_in', 'Select one DAT One search tab in the dedicated browser. Complete sign-in if prompted.')
                raise ValueError(self.message)
            result = ingest_snapshot(self.cache, pages[0].evaluate(SNAPSHOT))
            with self._guard:
                self.last_capture = dict(at=result['observed_at'], count=result['captured'], completeness='truncated')
            self._set('captured', 'Captured visible rows only. Availability, cargo measurements and co-loading permission remain unverified.')
            return dict(status=self.status(), result=result)
        except PermissionError as exc:
            self._set('human_required', str(exc))
            raise
        except ValueError as exc:
            self._set('needs_review', str(exc))
            raise
        except Exception:
            self._set('error', 'DAT browser disconnected or the page changed. Reopen the browser and retry capture; no automatic retry was performed.')
            self._close()
            raise ValueError(self.message) from None

    def _close(self):
        if self.context:
            try:
                self.context.close()
            except Exception:
                pass
            self.context = None
        if self.playwright:
            self.playwright.stop()
            self.playwright = None

    def close(self):
        self.pool.submit(self._close).result()
        self.pool.shutdown(wait=True)
        self._set('closed', 'Dedicated DAT browser is closed. Its private sign-in profile remains on this computer.')
