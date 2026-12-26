// Every teamofsilicons.com address this website uses, and the names that change them.
// Nothing outside this file spells one out, apart from documentation and tests.

/** This website. */
export const SITE = 'https://browser.teamofsilicons.com';
/** Browser's backend, which the pages call. */
export const BACKEND = 'https://backend.browser.teamofsilicons.com';
/** The Accounts pages: where people sign in and manage their account. */
export const ACCOUNTS = 'https://accounts.teamofsilicons.com';
export const DEVELOPERS = 'https://developers.teamofsilicons.com';
export const COMPANY = 'https://teamofsilicons.com';

/** What the server tells the dashboard and the sign-in page. */
export interface Endpoints { browser_backend_url: string; accounts_url: string }
type Environment = Record<string, string | undefined>;

/** An address without a path or secrets, over HTTPS. HTTP is only for this computer. */
export function origin(value: string, name: string): string {
  let url: URL;
  try { url = new URL(value); } catch { throw new Error(`${name} must be a web address.`); }
  const local = url.protocol === 'http:' && ['localhost', '127.0.0.1', '[::1]'].includes(url.hostname);
  if (url.protocol !== 'https:' && !local) throw new Error(`${name} must use HTTPS.`);
  if (url.username || url.password || url.search || url.hash || url.pathname !== '/') throw new Error(`${name} must be an address without a path, a query or a password.`);
  return url.origin;
}

const signInPages = new Map<string, Promise<string>>();
/** Whoever runs their own Accounts sets only its backend: Accounts itself says where people sign in. The answer is kept. */
function signInPage(backend: string): Promise<string> {
  let page = signInPages.get(backend);
  if (!page) {
    page = (async () => {
      const response = await fetch(`${backend}/.well-known/openid-configuration`, { redirect: 'error', signal: AbortSignal.timeout(5000) });
      if (!response.ok) throw new Error(`Accounts answered ${response.status}.`);
      const { authorization_endpoint } = await response.json() as { authorization_endpoint: string };
      return origin(new URL(authorization_endpoint).origin, 'The Accounts sign-in page');
    })();
    signInPages.set(backend, page);
    page.catch(() => signInPages.delete(backend));
  }
  return page;
}

/** Read on the server when a page is asked for, never while building, so one build works for any company. */
export async function endpoints(env: Environment): Promise<Endpoints> {
  const { SILICON_ACCOUNTS_URL: pages, SILICON_ACCOUNTS_BACKEND_URL: accounts } = env;
  return {
    browser_backend_url: origin(env.SILICON_BROWSER_BACKEND_URL || BACKEND, 'SILICON_BROWSER_BACKEND_URL'),
    accounts_url: pages ? origin(pages, 'SILICON_ACCOUNTS_URL') : accounts ? await signInPage(origin(accounts, 'SILICON_ACCOUNTS_BACKEND_URL')) : ACCOUNTS,
  };
}
