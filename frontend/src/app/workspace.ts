// Who is signed in, and everything that changes something. Reading goes through the cache (cache.ts, resources.ts).
import { createContext, useContext, useSyncExternalStore } from 'react';
import { acceptAuth, publicError, safeHttps, segment } from '@/lib/api';
import { goToAccounts, readEntry, type LoginAttempt } from '@/lib/auth';
import { contextKey } from '@/lib/session';
import type { AuthSession, PendingLive, Profile, Recording, Session } from '@/lib/types';
import { Cache, useResource, type Resource } from './cache';
import { hasMoved, match, navigate, paths } from './router';
import * as resources from './resources';
import type { Runtime } from './runtime';

export interface WorkspaceState {
  /** The signed-in account, or null when signed out. */
  auth: AuthSession | null;
  /** Every account saved in this browser. */
  accounts: AuthSession[];
  /** Why the sign-in page is showing, when there is a reason. */
  notice: string;
  /** This tab is on its way to Accounts. */
  signingIn: boolean;
  /** Someone sent a live link, and it waits for a sign-in. */
  invited: boolean;
}
export interface NewSession { name: string; description: string; ttl: string; profile_id?: string; language?: string }

export class Workspace {
  readonly api; readonly endpoints; readonly cache: Cache;
  private readonly saved;
  private state: WorkspaceState;
  private readonly listeners = new Set<() => void>();
  private invitation: PendingLive | null;
  /** The key a create was sent with, so pressing the button again after a lost answer never makes a second one. */
  private created: { body: string; key: string } | null = null;
  private opening = new Map<string, Promise<string>>();
  private leaving: ReturnType<typeof setTimeout> | undefined;

  constructor({ api, endpoints, saved, entry, restored }: Runtime) {
    this.api = api; this.endpoints = endpoints; this.saved = saved; this.invitation = entry.pending;
    this.cache = new Cache(api, () => this.check());
    this.state = { auth: restored, accounts: saved.all(), notice: entry.error, signingIn: false, invited: !!entry.pending };
  }
  getState = () => this.state;
  subscribe = (listener: () => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener); }; };
  private set(patch: Partial<WorkspaceState>) { this.state = { ...this.state, ...patch }; for (const listener of this.listeners) listener(); }

  /** The API drops a sign-in which can't be renewed. Say so, and show the sign-in page. */
  private check() {
    if (!this.state.auth || this.api.currentSession()) return;
    this.cache.clear();
    this.set({ auth: null, accounts: this.saved.all(), notice: 'Your sign-in ended. Log in again to continue.' });
  }
  /** Runs a change. Its error is for the caller to show; a lost sign-in shows the sign-in page as well. */
  private async change<T>(task: () => Promise<T>): Promise<T> { try { return await task(); } catch (error) { this.check(); throw error; } }

  // ---- accounts ----
  private async enter(result: AuthSession) {
    this.api.setSession(result); this.cache.clear(); this.opening.clear();
    const adding = this.state.auth !== null;
    this.set({ auth: result, accounts: this.saved.all(), notice: '' });
    if (adding || !match(location.pathname)) navigate(paths.sessions);
  }
  /** Carbons sign in on the Accounts page. This tab goes there and comes back signed in. */
  signIn = async () => {
    if (this.state.signingIn) return;
    this.set({ signingIn: true, notice: '' });
    // Back to the page that asked, with the live invitation that waits there. Another account starts with its sessions.
    const next = this.state.auth || !match(location.pathname) ? paths.sessions : location.pathname + (this.invitation ? `#${new URLSearchParams({ grant: this.invitation.grant })}` : '');
    try { goToAccounts(this.endpoints.accounts_url, await this.api.request<LoginAttempt>('/auth/attempts', 'POST', { identity_kind: 'carbon' }, null), next); }
    catch (error) { this.set({ signingIn: false }); throw error; }
  };
  /** Silicon sign-in with a token that works once. Nothing keeps it. */
  signInSilicon = async (value: string) => {
    const token = value.trim();
    if (!/^slt_[A-Za-z0-9_-]{1,16380}$/.test(token)) throw new Error('Enter the short-lived token from silicon-accounts login --app browser.');
    await this.enter(acceptAuth(await this.api.request<AuthSession>('/auth/exchange', 'POST', { short_lived_token: token, contract_version: 2 }, null), undefined, 'silicon'));
  };
  switchTo = (next: AuthSession) => {
    if (this.state.auth && contextKey(this.state.auth) === contextKey(next)) return;
    const stored = this.saved.all().find(item => contextKey(item) === contextKey(next));
    if (!stored) { this.set({ accounts: this.saved.all() }); throw new Error('That account has signed out. Sign in to it again.'); }
    this.follow(stored, true);
  };
  /** Signs out the current account only. Other accounts stay in the menu. */
  signOut = () => {
    const current = this.api.currentSession() ?? this.state.auth;
    if (current) this.saved.forget(current);
    this.follow(null, false);
  };
  private follow(next: AuthSession | null, persist: boolean) {
    this.api.setSession(next, persist); this.cache.clear(); this.opening.clear(); this.invitation = null;
    this.set({ auth: next, accounts: this.saved.all(), notice: '', invited: false });
    navigate(paths.sessions);
  }
  /** Follows sign-ins, account changes and sign-outs in other tabs. */
  start = () => {
    const synchronize = () => {
      const next = this.saved.load(), current = this.api.currentSession();
      // Another tab renewing the token changes nothing here.
      if ((!next && !current) || (next && current && contextKey(next) === contextKey(current))) { if (this.saved.all().length !== this.state.accounts.length) this.set({ accounts: this.saved.all() }); return; }
      if (next && !current) { this.api.setSession(next, false); this.cache.clear(); this.set({ auth: next, accounts: this.saved.all(), notice: '' }); }
      else this.follow(next, false);
    };
    const stored = (event: StorageEvent) => { if (event.key === this.saved.storageKey || event.key === null) synchronize(); };
    // Back from Accounts without signing in: the browser shows this page as it was left.
    const returned = (event: PageTransitionEvent) => { if (event.persisted) { this.set({ signingIn: false }); synchronize(); } };
    window.addEventListener('storage', stored); window.addEventListener('focus', synchronize); window.addEventListener('pageshow', returned);
    return () => { window.removeEventListener('storage', stored); window.removeEventListener('focus', synchronize); window.removeEventListener('pageshow', returned); };
  };

  // ---- changes ----
  private once(body: unknown) {
    const text = JSON.stringify(body);
    if (this.created?.body !== text) this.created = { body: text, key: crypto.randomUUID() };
    return this.created.key;
  }
  createSession = (input: NewSession) => this.change(async () => {
    const body = { ...input, incognito: !input.profile_id };
    const made = await this.api.call<Session>('/sessions', 'POST', body, this.once(body));
    this.created = null; this.cache.set(resources.session(made.id).key, made); this.cache.expire('/sessions?', '/profiles', '/usage');
    return made;
  });
  endSession = (item: Session, note: string) => this.change(async () => {
    const ended = await this.api.call<Session>(`/sessions/${segment(item.id)}/end`, 'POST', { note });
    if (ended?.id === item.id) this.cache.set(resources.session(item.id).key, ended);
    this.cache.expire('/sessions', '/recordings', '/usage');
  });
  createProfile = (body: { name: string; location: string; access?: string[] }) => this.change(async () => {
    const made = await this.api.call<Profile>('/profiles', 'POST', body, this.once(body));
    this.created = null; this.cache.expire('/profiles');
    return made;
  });
  saveProfile = (id: string, body: { name: string; access?: string[] }) => this.change(async () => {
    const changed = await this.api.call<Profile>(`/profiles/${segment(id)}`, 'PATCH', body);
    if (changed?.id === id) this.cache.set(resources.profile(id).key, changed);
    this.cache.expire('/profiles?');
  });
  retireProfile = (id: string, note: string) => this.change(async () => {
    await this.api.call(`/profiles/${segment(id)}/end`, 'POST', { note }); this.cache.expire('/profiles');
  });
  /** Asks for an archived recording. It takes up to two days. */
  requestRecording = (item: Recording) => this.change(async () => {
    await this.api.call(`/recordings/${segment(item.session_id)}/request`, 'POST'); this.cache.expire('/recordings');
  });
  hideRecording = (item: Recording) => this.change(async () => {
    await this.api.call(`/recordings/${segment(item.session_id)}/trash`, 'POST'); this.cache.expire('/recordings');
  });

  // ---- live view ----
  /** Whether to open at once. Opening makes someone a participant for good, so a page opened from outside asks first. */
  mayOpen = (item: Session | undefined, id: string) => this.invitation?.id === id || hasMoved() || (!!item && this.isIn(item));
  /** Someone sent a link to this session, which is readable only after joining. */
  isInvited = (id: string) => this.invitation?.id === id;
  isIn = (item: Session) => { const me = this.state.auth?.identity.id; return item.initiator_id === me || !!item.participant_ids?.includes(me ?? ''); };
  /** The viewer's address. An invitation is redeemed exactly once, however often the page renders. */
  openLive = (id: string): Promise<string> => {
    const running = this.opening.get(id);
    if (running) return running;
    let grant = this.invitation?.id === id ? this.invitation.grant : undefined;
    if (grant) { this.invitation = null; this.set({ invited: false }); }
    const task = this.change(async () => {
      if (!grant) {
        const url = new URL((await this.api.call<{ url: string }>(`/sessions/${segment(id)}/live`, 'POST')).url);
        if (url.origin !== location.origin) throw new Error('The live link did not match this website.');
        const invitation = readEntry(url).pending;
        if (invitation?.id !== id) throw new Error('The live link did not match this session.');
        grant = invitation.grant;
      }
      const url = safeHttps((await this.api.call<{ url: string }>(`/sessions/${segment(id)}/live/redeem`, 'POST', { grant })).url, location.origin);
      if (!url) throw new Error('The live browser link is invalid.');
      this.cache.expire(resources.session(id).key, '/sessions?');
      return url;
    });
    this.opening.set(id, task);
    void task.catch(() => { if (this.opening.get(id) === task) this.opening.delete(id); });
    return task;
  };
  /** Keeps the viewer's address while its page is open. Leaving forgets it, so coming back asks for a new one. */
  holdLive = (id: string) => {
    clearTimeout(this.leaving);
    return () => { this.leaving = setTimeout(() => this.opening.delete(id), 100); };
  };
}

const Context = createContext<Workspace | null>(null);
export const WorkspaceProvider = Context.Provider;
export function useWorkspace(): Workspace {
  const workspace = useContext(Context);
  if (!workspace) throw new Error('useWorkspace needs a WorkspaceProvider');
  return workspace;
}
export function useWorkspaceState(): WorkspaceState { const { subscribe, getState } = useWorkspace(); return useSyncExternalStore(subscribe, getState, getState); }
export function useApi<T>(resource: Resource<T> | null, every?: number) { return useResource(useWorkspace().cache, resource, every); }
export const message = publicError;
