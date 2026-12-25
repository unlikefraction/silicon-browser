// Moving between dashboard pages without loading a document. Every page has its own address, so links, reload, back and
// "open in a new tab" all work; hosting answers each of these addresses with the same exported page.
import { useSyncExternalStore, type MouseEvent } from 'react';
import Router from 'next/router';

export type Route =
  | { name: 'sessions' | 'new-session' | 'profiles' | 'new-profile' | 'recordings' | 'usage' | 'settings' }
  | { name: 'session' | 'live' | 'profile' | 'start'; id: string };
export type Section = 'sessions' | 'profiles' | 'recordings' | 'usage' | 'settings';

/** The page at an address, or null when the dashboard has none there. */
export function match(pathname: string): Route | null {
  const parts = pathname.split('/').filter(Boolean);
  const [section, id, rest] = parts;
  let key: string;
  try { key = decodeURIComponent((section === 'sessions' && id === 'new' ? rest : id) ?? ''); } catch { return null; }
  if (section === 'sessions') {
    if (!id) return { name: 'sessions' };
    if (id === 'new') return parts.length > 3 ? null : rest ? { name: 'start', id: key } : { name: 'new-session' };
    if (parts.length > 3 || (rest && rest !== 'live')) return null;
    return { name: rest ? 'live' : 'session', id: key };
  }
  if (section === 'profiles' && parts.length < 3) return !id ? { name: 'profiles' } : id === 'new' ? { name: 'new-profile' } : { name: 'profile', id: key };
  if (parts.length === 1 && (section === 'recordings' || section === 'usage' || section === 'settings')) return { name: section };
  return null;
}
export const paths = {
  sessions: '/sessions', newSession: '/sessions/new', profiles: '/profiles', newProfile: '/profiles/new', recordings: '/recordings', usage: '/usage', settings: '/settings',
  session: (id: string) => `/sessions/${encodeURIComponent(id)}`,
  live: (id: string) => `/sessions/${encodeURIComponent(id)}/live`,
  profile: (id: string) => `/profiles/${encodeURIComponent(id)}`,
  start: (profile: string) => `/sessions/new/${encodeURIComponent(profile)}`,
};
export const sectionOf = (pathname: string) => pathname.split('/')[1] as Section;

const listeners = new Set<() => void>();
const changed = () => { for (const listener of listeners) listener(); };
let moved = false;
/** False until someone follows a link: the page was opened from outside or reloaded. */
export const hasMoved = () => moved;

/** Takes over history from Next.js, which would load a document for addresses it did not build. */
export function startRouter(): () => void {
  Router.beforePopState(() => false);
  history.replaceState({ sb: true }, '', location.pathname);
  const popped = () => { moved = true; changed(); };
  window.addEventListener('popstate', popped);
  return () => window.removeEventListener('popstate', popped);
}
export function navigate(to: string, { replace = false } = {}) {
  if (to === location.pathname) return;
  moved = true;
  if (replace) history.replaceState({ sb: true }, '', to); else history.pushState({ sb: true }, '', to);
  changed();
  // Each page starts at its top. From 900px the page box scrolls, under that the document does.
  document.getElementById('main')?.scrollTo({ top: 0, behavior: 'instant' });
  window.scrollTo({ top: 0, behavior: 'instant' });
}
export function usePath(): string {
  return useSyncExternalStore(listener => { listeners.add(listener); return () => { listeners.delete(listener); }; }, () => location.pathname, () => '/sessions');
}
/** The dashboard address a link leads to, or null for other sites, other pages, downloads and new tabs. */
export function linkPath(target: EventTarget | null): string | null {
  const link = target instanceof Element ? target.closest('a[href]') : null;
  if (!(link instanceof HTMLAnchorElement) || link.origin !== location.origin || link.target || link.hasAttribute('download') || link.hash) return null;
  return match(link.pathname) ? link.pathname : null;
}
/** One click handler for every link in the dashboard. New-tab and other modified clicks stay with the browser. */
export function followLink(event: MouseEvent<HTMLElement>) {
  if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
  const path = linkPath(event.target);
  if (path) { event.preventDefault(); navigate(path); }
}
