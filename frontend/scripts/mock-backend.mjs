// An in-memory Browser API for the end-to-end checks and for screenshots. Nothing here reaches a real server.

export const BACKEND = 'http://127.0.0.1:8091';
export const ADA = { id: '11111111-1111-4111-8111-111111111111', name: 'Ada Lovelace', kind: 'carbon' };
export const ATLAS = { id: '33333333-3333-4333-9333-333333333333', name: 'Atlas', kind: 'silicon' };
const auth = (identity, generation = 1) => ({
  access_token: `eyJhbGciOiJFUzI1NiJ9.eyJzdWIiOiIke${identity.kind}${generation}.c2lnbmF0dXJl${generation}`,
  refresh_token: `sar_${identity.kind}_${generation}`,
  expires_at: '2099-01-01T00:00:00Z',
  identity,
});
export const ADA_AUTH = auth(ADA), ATLAS_AUTH = auth(ATLAS);
/** The localStorage value BrowserSession writes (historical shape with the `/browser` suffix and org). */
export const saved = (...sessions) => JSON.stringify({ active: `${sessions[0].identity.id}/browser`, sessions: sessions.map(session => ({ ...session, org: { id: 'browser', name: 'Browser' } })) });
export const ATTEMPT = '22222222-2222-4222-8222-222222222222';
export const STATE = `${ATTEMPT}.${'5f'.repeat(32)}`;
export const SLT = 'slt_e2e-Token_0123456789';

export const S1 = '0192f6a4-7c1e-7b2a-9d3e-5f1a2b3c4d5e', S2 = '0192f5d1-2a3b-7c4d-8e5f-6a7b8c9d0e1f', S3 = '0192f4b2-9c8d-7e6f-a5b4-c3d2e1f0a9b8', S4 = '0192f7e3-1d2c-7b3a-8f4e-5d6c7b8a9f0e', OLD = '0192c1a7-6b5c-7d4e-9f3a-2b1c0d9e8f7a';
const usage = (seconds, bytesIn, bytesOut, unclassified, micros) => ({ browser_seconds: seconds, proxy_bytes_in: bytesIn, proxy_bytes_out: bytesOut, proxy_bytes_unclassified: unclassified, ...(micros === undefined ? {} : { cost: { total: { micros, currency: 'USD' } } }) });
export const LIVE_GRANT = 'lg_9f2c41d07be35a68';
export const EXTRA_ACCESS = '44444444-4444-4444-8444-444444444444';

/** Sessions are live or over by the clock, so every time is relative to now. */
const minutes = offset => new Date(Date.now() + offset * 60_000).toISOString();
export function fixtures() {
  return {
    accounts: [{ uuid: ADA.id, id: 'c:ada' }, { uuid: ATLAS.id, id: 'si:atlas' }, { uuid: EXTRA_ACCESS, id: 'c:grace' }],
    sessions: [
      { id: S1, name: 'Vendor research', description: 'Compare three CRM vendors on pricing, API limits, and support.', status: 'active', incognito: false, profile_id: 'prf_research', language: 'en-US', initiator_id: ADA.id, participant_ids: [ADA.id, ATLAS.id], started_at: minutes(-21), expires_at: minutes(39), usage: usage(1260, 520_000_000, 180_000_000, 60_000_000, 12_300) },
      { id: S4, name: 'Price monitor', description: 'Check competitor prices every morning.', status: 'active', incognito: false, profile_id: 'prf_prices', language: 'en-US', initiator_id: ATLAS.id, participant_ids: [], started_at: minutes(-55), expires_at: minutes(5), usage: usage(300, 1_000_000, 1_000_000, 0, 900) },
      { id: S2, name: 'Checkout flow audit', description: 'Walk the staging checkout and note every friction point.', status: 'ended', incognito: true, language: 'de', location: { code: 'de', name: 'Germany' }, end_note: 'Eleven notes, three of them serious.', ended_at: minutes(-1430), initiator_id: ADA.id, participant_ids: [], started_at: minutes(-1440), expires_at: minutes(-1380), usage: usage(618, 300_000_000, 130_000_000, 40_000_000, 4_100) },
      { id: S3, name: 'Supplier onboarding', description: 'Fill the supplier portal forms with the shared test data.', status: 'expired', incognito: true, initiator_id: ADA.id, started_at: minutes(-2900), expires_at: minutes(-2885), usage: usage(120, 0, 0, 0) },
    ],
    profiles: [
      { id: 'prf_research', name: 'Research workspace', fingerprint: 'fp_7d1e', location: { code: 'de', name: 'Germany' }, access: [`@${ADA.id}`, `@${ATLAS.id}`], owner_id: ADA.id, sessions_run: 4, status: 'active' },
      { id: 'prf_retail', name: 'Retail checkout', fingerprint: 'fp_2b9a', location: { code: 'us', name: 'United States' }, access: [`@${ADA.id}`], owner_id: ADA.id, sessions_run: 12, status: 'retired' },
      { id: 'prf_prices', name: 'Price checks', fingerprint: 'fp_9c4d', location: { code: 'gb', name: 'United Kingdom' }, access: [`@${ATLAS.id}`, `@${ADA.id}`], owner_id: ATLAS.id, sessions_run: 31, status: 'active' },
    ],
    locations: [{ code: 'us', name: 'United States' }, { code: 'de', name: 'Germany' }, { code: 'gb', name: 'United Kingdom' }, { code: 'jp', name: 'Japan' }],
    recordings: [
      { session_id: S2, owner_id: ADA.id, session_name: 'Checkout flow audit', session_description: 'Walk the staging checkout and note every friction point.', status: 'available', created_at: minutes(-1429), duration_seconds: 2580, size_bytes: 48_200_000, briefcase_link: 'https://briefcase.example/recordings/checkout-flow-audit' },
      { session_id: S1, owner_id: ADA.id, session_name: 'Vendor research', session_description: 'Compare three CRM vendors on pricing, API limits, and support.', status: 'pending', created_at: minutes(-1), duration_seconds: 1260, size_bytes: 0 },
      { session_id: S3, owner_id: ADA.id, session_name: 'Supplier onboarding', session_description: 'Fill the supplier portal forms with the shared test data.', status: 'failed', created_at: minutes(-2884), duration_seconds: 120, size_bytes: 0, delivery_error: 'native_recording_unavailable', briefcase_link: 'http://briefcase.example/insecure' },
      { session_id: OLD, owner_id: ADA.id, session_name: 'Hotel prices', session_description: 'Compare rooms for the team week.', status: 'available', created_at: minutes(-9 * 1440), duration_seconds: 3480, size_bytes: 4_100_000, storage: 'archived', purge_at: minutes(171 * 1440) },
    ],
    usage: [
      { session_id: S1, started_at: minutes(-21), ...usage(1260, 520_000_000, 180_000_000, 60_000_000, 12_300) },
      { session_id: S2, started_at: minutes(-1440), ...usage(618, 300_000_000, 130_000_000, 40_000_000, 4_100) },
      { session_id: S3, started_at: minutes(-2900), ...usage(120, 0, 0, 0) },
    ],
    limits: { concurrent_browser_limit: 4, rate_limit: null, checked_at: minutes(-1) },
  };
}
export const EMPTY = { sessions: [], profiles: [], recordings: [], usage: [] };

class HttpError extends Error { constructor(status, message, code, details) { super(message); this.status = status; this.code = code; this.details = details; } }

/** An in-memory Browser API (`/api/v1`) with the response envelope, CORS, and bearer checks of the real one. */
export function createBackend(origin, { data = {}, failLimits = false } = {}) {
  const db = { ...fixtures(), ...structuredClone(data) };
  const tokens = new Map([[ADA_AUTH.access_token, ADA], [ATLAS_AUTH.access_token, ATLAS]]);
  const requests = [], unauthorized = [], gates = new Map(), failures = new Map();
  let recordingCalls = 0, created = 0;
  /** Newest first, filtered and cut into pages as the real lists are. The cursor is the last ID of the page before. */
  const list = (items, query, id, keep = {}) => {
    let found = items;
    for (const step of (query.get('filter') ?? '').split('->').map(text => text.trim()).filter(Boolean)) {
      const [facet, value] = [step.slice(0, step.indexOf(':')), step.slice(step.indexOf(':') + 1)], rule = keep[facet];
      if (!rule) throw new HttpError(400, `Unknown filter ${step}`, 'invalid_filter');
      found = found.filter(item => rule(item, value));
    }
    const from = query.get('cursor') ? found.findIndex(item => id(item) === query.get('cursor')) + 1 : 0, limit = Number(query.get('limit')) || Infinity;
    const page = found.slice(from, from + limit);
    return Object.assign(page, { cursor: from + limit < found.length ? id(page.at(-1)) : undefined });
  };
  const mine = (item, identity) => item.initiator_id === identity.id || !!item.participant_ids?.includes(identity.id);
  const visible = identity => db.sessions.filter(item => mine(item, identity) || (item.profile_id && db.profiles.find(profile => profile.id === item.profile_id)?.access.includes(`@${identity.id}`)));
  const keys = new Map();
  const session = (identity, id) => visible(identity).find(item => item.id === id) ?? (() => { throw new HttpError(404, 'Session not found.', 'not_found'); })();
  const profile = id => db.profiles.find(item => item.id === id) ?? (() => { throw new HttpError(404, 'Profile not found.'); })();
  const resolveAccess = (owner, selectors) => {
    if (!Array.isArray(selectors)) throw new HttpError(400, 'Access must be an array.');
    return [...new Set([`@${owner}`, ...selectors.map(value => {
      if (typeof value !== 'string') throw new HttpError(400, 'Invalid access selector.');
      const id = value.trim().replace(/^@/, '');
      if (/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/.test(id)) return `@${id}`;
      if (!/^(?:c|si):[a-z0-9_-]{3,30}(?:\.[a-z0-9_-]{3,30})?$/.test(id)) throw new HttpError(400, 'Invalid Carbon or Silicon ID.');
      return `@${db.accounts.find(account => account.id === id)?.uuid ?? id}`;
    })])];
  };
  const presentProfile = item => ({ ...item, access_grants: item.access.map(selector => {
    const pending = /^@(?:c|si):/.test(selector);
    return { selector, id: pending ? selector.slice(1) : db.accounts.find(account => `@${account.uuid}` === selector)?.id ?? null, pending };
  }) });
  const routes = [
    ['POST', /^\/auth\/exchange$/, ({ body }) => { if (body.short_lived_token !== SLT) throw new HttpError(400, 'The short-lived token is invalid or expired.'); return ATLAS_AUTH; }, false],
    ['POST', /^\/auth\/attempts$/, () => ({
      attempt_id: ATTEMPT, state: STATE,
      authorize_url: `https://accounts.teamofsilicons.com/authorize?${new URLSearchParams({ app_id: 'browser', state: STATE, response_type: 'code', code_challenge_method: 'S256', code_challenge: 'E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM', redirect_uri: `${origin}/auth/callback` })}`,
    }), false],
    ['POST', /^\/auth\/attempts\/([^/]+)\/exchange$/, ({ params: [id], body }) => { if (id !== ATTEMPT || body.state !== STATE || !/^sac_/.test(body.code)) throw new HttpError(400, 'Sign-in could not be completed.'); return ADA_AUTH; }, false],
    ['GET', /^\/sessions$/, ({ identity, query }) => list(visible(identity), query, item => item.id, {
      is: (item, value) => value === 'mine' ? mine(item, identity) : item.status === value,
      name: (item, value) => new RegExp(`^${value.toLowerCase().split('*').map(part => part.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('.*')}$`).test(item.name.toLowerCase()),
    })],
    ['POST', /^\/sessions$/, ({ identity, body, key }) => {
      if (keys.has(key)) return db.sessions.find(item => item.id === keys.get(key));
      const busy = body.profile_id && db.sessions.find(item => item.profile_id === body.profile_id && item.status === 'active');
      if (busy) throw new HttpError(409, 'profile already has a live session', 'profile_busy', { session_id: busy.id, actor_id: busy.initiator_id, expires_at: busy.expires_at });
      const item = { id: `0192f8a0-0000-7000-8000-00000000000${++created}`, name: body.name, description: body.description, status: 'active', incognito: body.incognito, language: body.language, initiator_id: identity.id, participant_ids: [], started_at: minutes(0), expires_at: minutes(parseInt(body.ttl, 10)), usage: usage(0, 0, 0, 0), ...(body.profile_id ? { profile_id: body.profile_id } : {}) };
      db.sessions.unshift(item);
      if (key) keys.set(key, item.id);
      return item;
    }],
    ['GET', /^\/sessions\/([^/]+)$/, ({ identity, params: [id] }) => session(identity, id)],
    ['POST', /^\/sessions\/([^/]+)\/end$/, ({ identity, params: [id], body }) => Object.assign(session(identity, id), { status: 'ended', ended_at: minutes(0), end_note: body.note })],
    ['POST', /^\/sessions\/([^/]+)\/live$/, ({ identity, params: [id] }) => { session(identity, id); return { url: `${origin}/sessions/${encodeURIComponent(id)}/live#grant=${LIVE_GRANT}` }; }],
    ['POST', /^\/sessions\/([^/]+)\/live\/redeem$/, ({ identity, params: [id], body }) => { if (!body?.grant) throw new HttpError(403, 'This live link has expired.', 'invalid_live_grant'); const item = db.sessions.find(entry => entry.id === id); item.participant_ids = [...new Set([...(item.participant_ids ?? []), identity.id])]; return { url: `https://live.example/#wss=signed&token=${id}` }; }],
    ['GET', /^\/profiles$/, ({ identity, query }) => list(db.profiles.filter(item => item.access.includes(`@${identity.id}`)).map(presentProfile), query, item => item.id)],
    ['GET', /^\/profiles\/([^/]+)$/, ({ params: [id] }) => presentProfile(profile(id))],
    ['POST', /^\/profiles$/, ({ identity, body }) => { const item = { id: `prf_new_${db.profiles.length}`, name: body.name, fingerprint: 'fp_new', location: db.locations.find(place => place.code === body.location), access: resolveAccess(identity.id, body.access), owner_id: identity.id, sessions_run: 0, status: 'active' }; db.profiles.push(item); return presentProfile(item); }],
    ['PATCH', /^\/profiles\/([^/]+)$/, ({ params: [id], body }) => {
      const item = profile(id);
      const access = body.access === undefined ? item.access : resolveAccess(item.owner_id, body.access);
      Object.assign(item, { name: body.name, access });
      return presentProfile(item);
    }],
    ['POST', /^\/profiles\/([^/]+)\/end$/, ({ params: [id], body }) => presentProfile(Object.assign(profile(id), { status: 'retired', ended_at: minutes(0), end_note: body.note }))],
    ['GET', /^\/proxy-locations$/, () => db.locations],
    ['GET', /^\/recordings$/, ({ query }) => {
      // The pending recording becomes available on the next refresh (the 10 s background poll in the recordings scenario).
      if (++recordingCalls > 1) for (const item of db.recordings) if (item.status === 'pending') Object.assign(item, { status: 'available', size_bytes: 31_500_000, briefcase_link: 'https://briefcase.example/recordings/vendor-research' });
      return list([...db.recordings].sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at)), query, item => item.session_id);
    }],
    ['POST', /^\/recordings\/([^/]+)\/request$/, ({ params: [id] }) => Object.assign(db.recordings.find(item => item.session_id === id), { storage: 'requested', requested_at: minutes(0) })],
    ['POST', /^\/recordings\/([^/]+)\/trash$/, ({ params: [id] }) => { db.recordings = db.recordings.filter(item => item.session_id !== id); return { session_id: id, status: 'trashed' }; }],
    ['GET', /^\/usage$/, ({ query }) => list(db.usage, query, item => item.session_id, { between: item => !!item })],
    ['GET', /^\/usage\/limits$/, () => { if (failLimits) throw new HttpError(503, 'Capacity check unavailable.'); return db.limits; }],
  ];

  async function handle(route) {
    const request = route.request();
    const cors = { 'Access-Control-Allow-Origin': origin, 'Access-Control-Allow-Headers': 'accept, authorization, content-type, idempotency-key', 'Access-Control-Allow-Methods': 'GET, POST, PATCH', 'Access-Control-Expose-Headers': 'x-sb-auth-rejected, x-request-id', Vary: 'Origin' };
    if (request.method() === 'OPTIONS') return route.fulfill({ status: 204, headers: cors });
    const url = new URL(request.url());
    const pathname = url.pathname.replace(/^\/api\/v1(?=\/)/, '');
    const raw = request.postData();
    const entry = { method: request.method(), pathname, authorization: request.headers().authorization, body: raw ? JSON.parse(raw) : undefined, query: url.searchParams, key: request.headers()['idempotency-key'] };
    requests.push(entry);
    const key = `${entry.method} ${pathname}`;
    let status = 200, payload;
    try {
      if (!url.pathname.startsWith('/api/v1/')) throw new HttpError(404, 'Not found.');
      if (gates.has(key)) await gates.get(key).promise;
      if (failures.has(key)) throw failures.get(key);
      const match = routes.map(([method, pattern, run, signedIn = true]) => ({ method, found: pattern.exec(pathname), run, signedIn })).find(item => item.method === entry.method && item.found);
      if (!match) throw new HttpError(404, 'Not found.');
      let identity = null;
      if (match.signedIn) {
        identity = tokens.get(entry.authorization?.replace(/^Bearer /, '')) ?? null;
        if (!identity) { unauthorized.push(key); throw new HttpError(401, 'Sign in to continue.'); }
      } else if (entry.authorization) unauthorized.push(`${key} (sent a token to a sign-in endpoint)`);
      const answer = match.run({ identity, body: entry.body, query: entry.query, key: entry.key, params: match.found.slice(1).map(decodeURIComponent) });
      payload = { data: structuredClone(Array.isArray(answer) ? [...answer] : answer), ...(answer?.cursor ? { next_cursor: answer.cursor } : {}) };
    } catch (error) {
      if (!(error instanceof HttpError)) throw error;
      status = error.status;
      payload = { error: { code: error.code ?? 'internal', message: error.message, ...(error.details ? { details: error.details } : {}), request_id: '0192f8b1-e2e0-7000-8000-000000000001' } };
    }
    return route.fulfill({ status, headers: { ...cors, 'Content-Type': 'application/json' }, body: JSON.stringify(payload) });
  }

  return {
    db, requests, unauthorized, handle,
    join(account) {
      db.accounts.push(account);
      for (const item of db.profiles) item.access = [...new Set(item.access.map(selector => selector === `@${account.id}` ? `@${account.uuid}` : selector))];
    },
    /** Requests other than CORS preflights, optionally for one `METHOD /path`. */
    sent: key => key ? requests.filter(item => `${item.method} ${item.pathname}` === key) : requests,
    /** Holds every `METHOD /path` response until the returned release function runs. */
    hold(key) { let release; const promise = new Promise(resolve => { release = resolve; }); gates.set(key, { promise }); return () => { gates.delete(key); release(); }; },
    fail(key, status, message, code) { failures.set(key, new HttpError(status, message, code)); },
    restore(key) { failures.delete(key); },
  };
}
