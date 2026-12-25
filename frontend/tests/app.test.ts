import test from 'node:test';
import assert from 'node:assert/strict';
import { Cache } from '../src/app/cache';
import { lastDays, loadMore, sessions } from '../src/app/resources';
import { match, paths } from '../src/app/router';
import type { BrowserApi } from '../src/lib/api';
import { perDay } from '../src/lib/format';
import type { List, Session, Usage } from '../src/lib/types';

const api = {} as BrowserApi;
const later = <T>() => { let resolve!: (value: T) => void, reject!: (error: unknown) => void; const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; };

test('every dashboard address names one page, and its own links lead back to it', () => {
  for (const [path, route] of [
    [paths.sessions, { name: 'sessions' }], [paths.newSession, { name: 'new-session' }], [paths.start('p 1/2'), { name: 'start', id: 'p 1/2' }], [paths.session('s1'), { name: 'session', id: 's1' }], [paths.live('s1'), { name: 'live', id: 's1' }],
    [paths.profiles, { name: 'profiles' }], [paths.newProfile, { name: 'new-profile' }], [paths.profile('p1'), { name: 'profile', id: 'p1' }], [paths.recordings, { name: 'recordings' }], [paths.usage, { name: 'usage' }], [paths.settings, { name: 'settings' }],
  ] as const) assert.deepEqual(match(path), route, path);
  for (const path of ['/', '/docs', '/sessions/s1/other', '/sessions/s1/live/more', '/profiles/p1/edit', '/usage/today', '/sessions/%E0%A4%A']) assert.equal(match(path), null, path);
});

test('the cache joins equal requests, answers at once, and keeps what it has when a refresh fails', async () => {
  const failures: unknown[] = [], cache = new Cache(api, error => failures.push(error));
  let calls = 0, next = later<string>();
  const resource = { key: '/a', load: () => { calls++; return next.promise; } };
  const first = cache.load(resource), second = cache.load(resource);
  assert.equal(calls, 1); assert(cache.get('/a').busy); next.resolve('one'); await Promise.all([first, second]);
  assert.equal(cache.get('/a').data, 'one');
  await cache.load(resource); assert.equal(calls, 1, 'recent answers are not asked for again');
  next = later(); const refresh = cache.load(resource, true); assert.equal(cache.get('/a').data, 'one', 'the old answer stays while asking');
  const error = new Error('busy'); next.reject(error); await refresh;
  assert.deepEqual([cache.get('/a').data, cache.get('/a').error, failures], ['one', error, [error]]);
  next = later(); next.resolve('two'); await cache.load(resource); assert.deepEqual([cache.get('/a').data, cache.get('/a').error], ['two', undefined], 'an error is asked about again');
  let heard = 0; cache.subscribe('/a', () => heard++); cache.expire('/a'); assert.equal(heard, 1); next = later(); next.resolve('three'); await cache.load(resource); assert.equal(cache.get('/a').data, 'three');
});

test('an answer that arrives after switching account is thrown away', async () => {
  const cache = new Cache(api), slow = later<string>(), resource = { key: '/a', load: () => slow.promise };
  const pending = cache.load(resource); cache.clear(); slow.resolve('someone else'); await pending;
  assert.equal(cache.get('/a').data, undefined);
  await cache.load({ key: '/a', load: async () => 'mine' }); assert.equal(cache.get('/a').data, 'mine');
});

test('a long list keeps the pages already loaded when it refreshes, and never shows an item twice', async () => {
  let all = Array.from({ length: 130 }, (_, index) => ({ id: `s${130 - index}` }) as Session);
  const server = { list: async (_path: string, { limit = 0, cursor }: { limit?: number; cursor?: string }) => { const from = cursor ? all.findIndex(item => item.id === cursor) + 1 : 0, items = all.slice(from, from + limit); return { items, next_cursor: from + limit < all.length ? items.at(-1)!.id : null }; } } as unknown as BrowserApi;
  const cache = new Cache(server), list = sessions(), ids = () => cache.get<List<Session>>(list.key).data!.items.map(item => item.id);
  await cache.load(list); assert.equal(ids().length, 50);
  await loadMore(cache, server, '/sessions', '', list.key); assert.equal(ids().length, 100);
  all = [{ id: 's131' } as Session, ...all]; await cache.load(list, true);
  assert.equal(ids().length, 101); assert.equal(new Set(ids()).size, 101); assert.equal(ids()[0], 's131');
  await loadMore(cache, server, '/sessions', '', list.key); await loadMore(cache, server, '/sessions', '', list.key);
  assert.deepEqual(ids(), all.map(item => item.id));
});

test('usage days are UTC, include empty days, and add up', () => {
  const now = Date.parse('2026-12-25T00:30:00Z'), row = (started_at: string, browser_seconds: number) => ({ started_at, browser_seconds }) as Usage;
  assert.equal(lastDays(30, new Date(now)), 'between:26-11-2026=25-12-2026');
  const bars = perDay([row('2026-12-24T23:59:59Z', 60), row('2026-12-24T01:00:00Z', 120), row('2026-12-25T00:10:00Z', 30), row('2026-10-01T00:00:00Z', 999)], 7, now);
  assert.deepEqual(bars.map(bar => bar.value), [0, 0, 0, 0, 0, 3, .5]); assert.equal(bars.at(-1)!.key, '2026-12-25');
});
