// What the API answered, kept while the page is open. A page shows what is here at once and refreshes it in the background,
// so going back is instant and nobody waits for something they have already seen.
import { useCallback, useEffect, useSyncExternalStore } from 'react';
import type { BrowserApi } from '@/lib/api';

export interface Resource<T> {
  key: string;
  load: (api: BrowserApi, known: T | undefined) => Promise<T>;
}
export interface Entry<T = unknown> { data?: T; error?: unknown; /** A request is under way. */ busy: boolean; at: number }
const EMPTY: Entry = { busy: false, at: 0 };
/** Younger than this counts as current: coming back to a page does not ask again. */
const FRESH = 4000;

export class Cache {
  private entries = new Map<string, Entry>();
  private running = new Map<string, Promise<void>>();
  private listeners = new Map<string, Set<() => void>>();
  /** Goes up on every account change, so an answer that arrives late never shows in another account. */
  private epoch = 0;
  constructor(private api: BrowserApi, private failed: (error: unknown) => void = () => {}) {}

  get<T>(key: string): Entry<T> { return (this.entries.get(key) ?? EMPTY) as Entry<T>; }
  set<T>(key: string, data: T) { this.write(key, { data, busy: this.running.has(key), at: Date.now() }); }
  private write(key: string, entry: Entry) {
    this.entries.set(key, entry);
    for (const listener of this.listeners.get(key) ?? []) listener();
  }
  subscribe(key: string, listener: () => void) {
    const set = this.listeners.get(key) ?? new Set();
    this.listeners.set(key, set.add(listener));
    return () => { set.delete(listener); };
  }
  /** Asks unless the answer is recent. Requests for the same thing join the one already under way. */
  load<T>(resource: Resource<T>, force = false): Promise<void> {
    const { key } = resource, known = this.get<T>(key);
    const running = this.running.get(key);
    if (running) return running;
    if (!force && known.at && !known.error && Date.now() - known.at < FRESH) return Promise.resolve();
    const epoch = this.epoch;
    const task = resource.load(this.api, known.data).then(
      data => { if (epoch === this.epoch) { this.running.delete(key); this.write(key, { data, busy: false, at: Date.now() }); } },
      error => {
        if (epoch !== this.epoch) return;
        this.running.delete(key);
        this.write(key, { ...this.get(key), error, busy: false });
        this.failed(error);
      });
    this.running.set(key, task);
    this.write(key, { ...known, busy: true });
    return task;
  }
  /** Marks answers as old after a change. What is on screen is asked for again at once by its page. */
  expire(...prefixes: string[]) {
    for (const [key, entry] of this.entries) if (prefixes.some(prefix => key.startsWith(prefix))) this.write(key, { ...entry, error: undefined, at: 1 });
  }
  /** Forgets everything: another account, or signed out. */
  clear() {
    this.epoch++; this.running.clear();
    const keys = [...this.entries.keys()];
    this.entries.clear();
    for (const key of keys) for (const listener of this.listeners.get(key) ?? []) listener();
  }
}

/** Something from the API, kept current while its page is open: on return to the window, after changes, and every `every` ms. */
export function useResource<T>(cache: Cache, resource: Resource<T> | null, every?: number) {
  const key = resource?.key ?? '';
  const subscribe = useCallback((listener: () => void) => cache.subscribe(key, listener), [cache, key]);
  const entry = useSyncExternalStore(subscribe, () => cache.get<T>(key), () => EMPTY as Entry<T>);
  const old = entry.at <= 1 && !entry.busy && !entry.error;
  useEffect(() => { if (resource) void cache.load(resource); }, [cache, key]); // eslint-disable-line react-hooks/exhaustive-deps -- the key names the resource
  useEffect(() => { if (resource && old) void cache.load(resource); }, [old]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (!resource) return;
    const look = () => { if (document.visibilityState === 'visible') void cache.load(resource); };
    const timer = every ? setInterval(() => { if (document.visibilityState === 'visible') void cache.load(resource, true); }, every) : undefined;
    window.addEventListener('focus', look); window.addEventListener('online', look); document.addEventListener('visibilitychange', look);
    return () => { clearInterval(timer); window.removeEventListener('focus', look); window.removeEventListener('online', look); document.removeEventListener('visibilitychange', look); };
  }, [cache, key, every]); // eslint-disable-line react-hooks/exhaustive-deps
  const refresh = useCallback(() => resource ? cache.load(resource, true) : Promise.resolve(), [cache, key]); // eslint-disable-line react-hooks/exhaustive-deps
  return { data: entry.data, error: entry.error, busy: entry.busy, /** Nothing to show yet. */ waiting: entry.data === undefined && !entry.error, refresh };
}
