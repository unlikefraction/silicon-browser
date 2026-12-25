// The page's one API client, saved sign-ins and entry URL. Created on first use in the browser, never during the static export.
import { BrowserApi } from '@/lib/api';
import { readEntry } from '@/lib/auth';
import { takeEntryHref } from '@/lib/entry';
import { BrowserSession } from '@/lib/session';

function create() {
  /** The sign-in callback, live invitation or entry error in the URL this page was opened with. */
  const entry = readEntry(new URL(takeEntryHref()));
  // public/boot.js already removed one-use credentials and live grants; repeat it in case the page was opened another way.
  if (location.hash || location.search) history.replaceState(history.state, '', entry.cleanPath);
  const saved = new BrowserSession(process.env.SB_BACKEND_ORIGIN);
  const api = new BrowserApi(process.env.SB_BACKEND_ORIGIN, undefined, (value, previous) => saved.save(value, previous), (session, exchange) => saved.refresh(session, exchange));
  // The sign-in callback only exchanges its code, so it does not renew or use an account that is signed in already.
  const restored = entry.callback ? null : saved.load();
  if (restored) api.setSession(restored, false);
  return { entry, saved, api, restored };
}
export type Runtime = ReturnType<typeof create>;
let current: Runtime | undefined;
export const runtime = (): Runtime => current ??= create();
