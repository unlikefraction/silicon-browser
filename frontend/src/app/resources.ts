import type { BrowserApi } from '@/lib/api';
import { segment } from '@/lib/api';
import type { List, Location, Profile, Recording, Session, Usage, UsageLimits } from '@/lib/types';
import type { Cache, Resource } from './cache';
import { match } from './router';

const PAGE = 50;
/** A list by its first page. Pages already loaded below it stay, so a refresh never makes a long list jump back. */
function paged<T>(path: string, filter: string, id: (item: T) => string): Resource<List<T>> {
  return {
    key: `${path}?${filter}`,
    load: async (api, known) => {
      const first = await api.list<T>(path, { filter, limit: PAGE });
      const last = first.items.at(-1);
      const at = known && last ? known.items.findIndex(item => id(item) === id(last)) : -1;
      return known && at >= 0 && at < known.items.length - 1 ? { items: [...first.items, ...known.items.slice(at + 1)], next_cursor: known.next_cursor } : first;
    },
  };
}
const one = <T>(path: string): Resource<T> => ({ key: path, load: api => api.read<T>(path) });
const whole = <T>(path: string, filter = ''): Resource<List<T>> => ({ key: `${path}?${filter}&all`, load: api => api.list<T>(path, { filter }) });

export const sessions = (filter = '') => paged<Session>('/sessions', filter, item => item.id);
export const recordings = () => paged<Recording>('/recordings', '', item => item.session_id);
export const session = (id: string) => one<Session>(`/sessions/${segment(id)}`);
export const profile = (id: string) => one<Profile>(`/profiles/${segment(id)}`);
export const profiles = () => whole<Profile>('/profiles');
export const locations = () => one<Location[]>('/proxy-locations');
export const usage = (filter: string) => whole<Usage>('/usage', filter);
export const limits = () => one<UsageLimits>('/usage/limits');

/** Adds the next page to a list that is on screen. */
export async function loadMore<T>(cache: Cache, api: BrowserApi, path: string, filter: string, key: string) {
  const known = cache.get<List<T>>(key).data;
  if (!known?.next_cursor) return;
  const next = await api.list<T>(path, { filter, limit: PAGE, cursor: known.next_cursor });
  const now = cache.get<List<T>>(key).data;
  if (now?.next_cursor === known.next_cursor) cache.set(key, { items: [...now.items, ...next.items], next_cursor: next.next_cursor });
}

const day = (date: Date) => `${String(date.getUTCDate()).padStart(2, '0')}-${String(date.getUTCMonth() + 1).padStart(2, '0')}-${date.getUTCFullYear()}`;
/** The usage filter for the last `days` days, today included. Days are UTC, as in the API. */
export const lastDays = (days: number, now = new Date()) => `between:${day(new Date(now.getTime() - (days - 1) * 864e5))}=${day(now)}`;

/** What a page will ask for, to ask while the pointer is still on its link. Never opens a live view: that joins the session. */
export function preload(cache: Cache, pathname: string) {
  const route = match(pathname);
  const wanted: Resource<any>[] = [];
  const want = (...items: Resource<any>[]) => { wanted.push(...items); };
  switch (route?.name) {
    case 'sessions': want(sessions(), profiles()); break;
    case 'session': case 'live': want(session(route.id), profiles()); break;
    case 'new-session': want(profiles()); break;
    case 'start': want(profiles()); break;
    case 'profiles': want(profiles()); break;
    case 'new-profile': want(locations()); break;
    case 'profile': want(profile(route.id)); break;
    case 'recordings': want(recordings()); break;
    case 'usage': want(usage(lastDays(30)), limits()); break;
  }
  for (const resource of wanted) void cache.load(resource);
}
