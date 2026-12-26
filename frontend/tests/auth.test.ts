import test from 'node:test';
import assert from 'node:assert/strict';
import { goToAccounts, loginUrl, readEntry, takeAttempt } from '../src/lib/auth';
import { ACCOUNTS } from '../src/lib/endpoints';

const origin = 'https://browser.teamofsilicons.com';
function attempt() {
  const attempt_id = '11111111-1111-4111-8111-111111111111', state = `${attempt_id}.${'a'.repeat(64)}`;
  const url = new URL('/authorize', ACCOUNTS);
  url.search = new URLSearchParams({ app_id:'browser', redirect_uri:`${origin}/auth/callback`, response_type:'code', state, code_challenge:'b'.repeat(43), code_challenge_method:'S256' }).toString();
  return { attempt_id, state, authorize_url:url.href };
}
test('Carbon sign-in uses the backend PKCE attempt and only the Accounts authorize page', () => {
  const valid = attempt();
  assert.equal(loginUrl(origin, ACCOUNTS, valid), valid.authorize_url);
  for (const change of [
    (url: URL) => { url.hostname = 'evil.example'; },
    (url: URL) => { url.pathname = '/login'; },
    (url: URL) => { url.searchParams.set('state', 'another'); },
    (url: URL) => { url.searchParams.set('code_challenge_method', 'plain'); },
    (url: URL) => { url.searchParams.set('redirect_uri', `${origin}/auth/callback?attempt_id=another`); },
    (url: URL) => { url.searchParams.set('redirect_uri', 'https://evil.example/auth/callback?attempt_id=request-id'); },
  ]) {
    const url = new URL(valid.authorize_url); change(url);
    assert.throws(() => loginUrl(origin, ACCOUNTS, {...valid, authorize_url:url.href}));
  }
});
test('callback codes and live grants are stripped from the displayed entry URL', () => {
  const request = attempt();
  const callback = readEntry(new URL(`${origin}/auth/callback?state=${request.state}&code=sac_private#extra`));
  assert.equal(callback.callback?.attempt, request.attempt_id);
  assert.equal(callback.cleanPath, '/auth/callback'); assert.equal(callback.callback?.code, 'sac_private');
  const live = readEntry(new URL(`${origin}/sessions/session%201/live#grant=private&org=browser`));
  assert.deepEqual(live.pending, {id:'session 1',grant:'private'}); assert.equal(live.cleanPath, '/sessions/session%201/live');
});
test('retired organization and testing invitations cannot be redeemed in Browser', () => {
  for (const selector of ['org=tos', 'org=browser&org=browser', 'test=11111111-1111-4111-8111-111111111111']) {
    const invalid = readEntry(new URL(`${origin}/sessions/session-1/live#grant=private&${selector}`));
    assert.equal(invalid.pending, null); assert.match(invalid.error, /older workspace/);
  }
});
test('unrelated and malformed routes cannot create a live handoff', () => {
  for (const path of ['/other#grant=x', '/sessions/%zz/live#grant=x', '/sessions/id/live']) assert.equal(readEntry(new URL(`${origin}${path}`)).pending, null);
});
/** Runs with this tab's own storage and address. */
function inTab(run: (tab: { opened: string[]; stored: Map<string, string> }) => void) {
  const before = { sessionStorage: globalThis.sessionStorage, location: globalThis.location }, opened: string[] = [], stored = new Map<string, string>();
  globalThis.sessionStorage = { getItem: (key: string) => stored.get(key) ?? null, setItem: (key: string, value: string) => { stored.set(key, value); }, removeItem: (key: string) => { stored.delete(key); } } as unknown as Storage;
  globalThis.location = { origin, assign: (url: string) => { opened.push(url); } } as unknown as Location;
  try { run({ opened, stored }); } finally { Object.assign(globalThis, before); }
}
test('signing in moves this tab to Accounts, and only its own answer is accepted, once', () => inTab(({ opened }) => {
  const request = attempt(), callback = { nonce: request.state, attempt: request.attempt_id, code: 'sac_once' };
  assert.equal(takeAttempt(callback), null, 'a sign-in this tab did not start');
  for (const wrong of [{ ...callback, nonce: 'another' }, { ...callback, attempt: 'another' }, { ...callback, code: 'sar_wrong' }, { ...callback, code: 'sac_bad\nvalue' }, { ...callback, code: null }]) {
    goToAccounts(ACCOUNTS, request, '/sessions');
    assert.equal(takeAttempt(wrong), null);
    assert.equal(takeAttempt(callback), null, 'a wrong answer ends the attempt');
  }
  goToAccounts(ACCOUNTS, request, '/sessions');
  assert.equal(opened.at(-1), request.authorize_url);
  assert.equal(takeAttempt(callback)?.attempt_id, request.attempt_id);
  assert.equal(takeAttempt(callback), null);
}));
test('an attempt ends after ten minutes, and never starts for another address', () => inTab(({ opened, stored }) => {
  const request = attempt(), callback = { nonce: request.state, attempt: request.attempt_id, code: 'sac_once' };
  goToAccounts(ACCOUNTS, request, '/sessions');
  const [key, value] = [...stored][0]!;
  stored.set(key, JSON.stringify({ ...JSON.parse(value), created: Date.now() - 600001 }));
  assert.equal(takeAttempt(callback), null);
  assert.throws(() => goToAccounts(ACCOUNTS, { ...request, authorize_url: 'https://evil.example/authorize' }, '/sessions'));
  assert.equal(opened.length, 1); assert.equal(stored.size, 0);
}));
test('a tab remembers the page it came from', () => inTab(() => {
  const request = attempt();
  goToAccounts(ACCOUNTS, request, '/profiles');
  assert.equal(takeAttempt({ nonce: request.state, attempt: request.attempt_id, code: 'sac_once' })?.next, '/profiles');
}));
