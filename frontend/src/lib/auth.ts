import type { PendingLive } from './types';
export const ACCOUNTS_APP_ID = 'browser';
const CODE = /^sac_[A-Za-z0-9_-]{1,16380}$/;
const STATE = /^[a-f\d]{8}(?:-[a-f\d]{4}){3}-[a-f\d]{12}\.[a-f\d]{64}$/i;
export function readEntry(url: URL) {
  const match = url.pathname.match(/^\/sessions\/([^/]+)\/live\/?$/);
  let pending: PendingLive | null = null;
  let error = '';
  try {
    const fragment = new URLSearchParams(url.hash.slice(1)), grant = fragment.get('grant'), workspace = fragment.get('org');
    if (match && grant && grant.length <= 16384) {
      if (fragment.has('test') || (fragment.has('org') && (fragment.getAll('org').length !== 1 || workspace !== 'browser'))) throw new Error('This invitation belongs to an older workspace. Request a new Browser invitation.');
      pending = { id: decodeURIComponent(match[1]!), grant };
    }
  } catch (cause) { error = cause instanceof URIError ? 'The live invitation has an invalid session ID. Request a new invitation.' : (cause as Error).message; }
  const state = url.searchParams.get('state');
  const callback = url.pathname === '/auth/callback' ? { nonce: state, attempt: STATE.test(state || '') ? state!.split('.')[0]! : null, code: url.searchParams.get('code') } : null;
  if (callback && url.searchParams.has('error')) error = 'Sign-in was not completed. You can start again.';
  return { pending, callback, cleanPath: url.pathname, error };
}
export interface LoginAttempt { attempt_id: string; state: string; authorize_url: string }
export interface LoginCallback { nonce: string | null; attempt: string | null; code: string | null }
const REDIRECT_ATTEMPT = 'silicon-browser:accounts-attempt';
/** Checks the sign-in address the backend made: it must lead to the Accounts pages at `accounts` and back to this website. */
export function loginUrl(origin: string, accounts: string, attempt: LoginAttempt) {
  const login = new URL(attempt.authorize_url), callback = new URL(login.searchParams.get('redirect_uri') || '', origin);
  if (attempt.state.split('.')[0] !== attempt.attempt_id || !STATE.test(attempt.state) || login.origin !== accounts || login.username || login.password || login.hash || login.pathname !== '/authorize' ||
      login.searchParams.get('app_id') !== ACCOUNTS_APP_ID || login.searchParams.get('state') !== attempt.state || login.searchParams.get('response_type') !== 'code' ||
      login.searchParams.get('code_challenge_method') !== 'S256' || !/^[A-Za-z0-9_-]{43}$/.test(login.searchParams.get('code_challenge') || '') ||
      callback.origin !== origin || callback.pathname !== '/auth/callback' || callback.search || callback.hash || callback.username || callback.password) throw new Error('The sign-in address did not match this Browser attempt. Start sign-in again.');
  return login.href;
}
/** What this tab remembers while it is away at Accounts: its attempt, and the page to open afterwards. */
interface Pending { attempt_id: string; state: string; created: number; next: string }
/** Sends this tab to Accounts, which does the rest and comes back to /auth/callback with a code that works once. */
export function goToAccounts(accounts: string, attempt: LoginAttempt, next: string) {
  const url = loginUrl(location.origin, accounts, attempt);
  const pending: Pending = { attempt_id: attempt.attempt_id, state: attempt.state, created: Date.now(), next };
  sessionStorage.setItem(REDIRECT_ATTEMPT, JSON.stringify(pending));
  location.assign(url);
}
/** Takes this tab's attempt when the callback answers it. It can be taken once. */
export function takeAttempt(callback: LoginCallback): Pending | null {
  try {
    const pending = JSON.parse(sessionStorage.getItem(REDIRECT_ATTEMPT) || 'null') as Pending | null;
    sessionStorage.removeItem(REDIRECT_ATTEMPT);
    const age = Date.now() - (pending?.created ?? NaN);
    return pending && pending.state === callback.nonce && pending.attempt_id === callback.attempt && age >= 0 && age <= 600000 && CODE.test(callback.code || '') ? pending : null;
  } catch { return null; }
}
