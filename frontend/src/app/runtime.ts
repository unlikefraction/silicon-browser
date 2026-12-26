// The page's one API client, saved sign-ins and entry URL. Created once, in the browser, never on the server.
import { BrowserApi } from '@/lib/api';
import { readEntry } from '@/lib/auth';
import type { Endpoints } from '@/lib/endpoints';
import { takeEntryHref } from '@/lib/entry';
import { BrowserSession } from '@/lib/session';

function create(endpoints: Endpoints) {
  /** The sign-in callback, live invitation or entry error in the URL this page was opened with. */
  const entry = readEntry(new URL(takeEntryHref()));
  // public/boot.js already removed one-use credentials and live grants; repeat it in case the page was opened another way.
  if (location.hash || location.search) history.replaceState(history.state, '', entry.cleanPath);
  // Sign-ins are saved for one backend, so another backend never gets them.
  const saved = new BrowserSession(endpoints.browser_backend_url);
  const api = new BrowserApi(endpoints.browser_backend_url, undefined, (value, previous) => saved.save(value, previous), (session, exchange) => saved.refresh(session, exchange));
  // The sign-in callback only exchanges its code, so it does not renew or use an account that is signed in already.
  const restored = entry.callback ? null : saved.load();
  if (restored) api.setSession(restored, false);
  return { endpoints, entry, saved, api, restored };
}
export type Runtime = ReturnType<typeof create>;
let current: Runtime | undefined;
/** The page calls this first, with the addresses the server gave it (src/lib/serve.ts). */
export const start = (endpoints: Endpoints): Runtime => current ??= create(endpoints);
export function runtime(): Runtime {
  if (!current) throw new Error('The page has not called start().');
  return current;
}
