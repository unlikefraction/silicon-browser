import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import type { AddressInfo } from 'node:net';
import { runInNewContext } from 'node:vm';
import type { GetServerSidePropsContext } from 'next';
import { endpoints } from '../src/lib/endpoints';
import { withEndpoints } from '../src/lib/serve';

const policy = (connect: string) => `default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; connect-src ${connect}; img-src 'self' data:; frame-src https:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'`;
const readJson = async (relative: string) => JSON.parse(await readFile(new URL(relative, import.meta.url), 'utf8'));

test('addresses have defaults, can each be changed, and refuse unsafe values', async () => {
  const ours = { browser_backend_url: 'https://backend.browser.teamofsilicons.com', accounts_url: 'https://accounts.teamofsilicons.com' };
  assert.deepEqual(await endpoints({}), ours);
  assert.deepEqual(await endpoints({ SILICON_BROWSER_BACKEND_URL: '', SB_PUBLIC_BACKEND_URL: 'https://old.example' }), ours, 'a blank setting is not set, and the earlier name sets nothing');
  assert.deepEqual(await endpoints({ SILICON_BROWSER_BACKEND_URL: 'http://127.0.0.1:8091/', SILICON_ACCOUNTS_URL: 'https://accounts.example' }), { browser_backend_url: 'http://127.0.0.1:8091', accounts_url: 'https://accounts.example' });
  for (const value of ['http://backend.example', 'https://a:b@backend.example', 'https://backend.example/api', 'https://backend.example?x=y', 'https://backend.example#x', 'backend.example', "https://a.example;script-src 'unsafe-inline'"]) {
    await assert.rejects(endpoints({ SILICON_BROWSER_BACKEND_URL: value }), /SILICON_BROWSER_BACKEND_URL/, value);
    await assert.rejects(endpoints({ SILICON_ACCOUNTS_URL: value }), /SILICON_ACCOUNTS_URL/, value);
    await assert.rejects(endpoints({ SILICON_ACCOUNTS_BACKEND_URL: value }), /SILICON_ACCOUNTS_BACKEND_URL/, value);
  }
});

test('with its own Accounts a company sets one address: the sign-in page comes from there, is asked for once, and a failure is not kept', async t => {
  let asked = 0, answer: [number, unknown] = [503, {}];
  const accounts = createServer((request, response) => { asked++; assert.equal(request.url, '/.well-known/openid-configuration'); response.writeHead(answer[0]).end(JSON.stringify(answer[1])); });
  await new Promise<void>(resolve => accounts.listen(0, '127.0.0.1', resolve));
  t.after(() => accounts.close());
  const env = { SILICON_ACCOUNTS_BACKEND_URL: `http://127.0.0.1:${(accounts.address() as AddressInfo).port}` };
  await assert.rejects(endpoints(env), /503/);
  answer = [200, { issuer: 'https://name.example', authorization_endpoint: 'http://sign-in.example/authorize' }];
  await assert.rejects(endpoints(env), /HTTPS/, 'an unsafe sign-in page is refused');
  answer = [200, { issuer: 'https://name.example', authorization_endpoint: 'https://sign-in.example/authorize' }];
  for (let time = 0; time < 2; time++) assert.equal((await endpoints(env)).accounts_url, 'https://sign-in.example');
  assert.equal(asked, 3);
});

test('the dashboard gets the addresses when it is asked for, may call only the backend, and its page never holds the query', async t => {
  const before = process.env.SILICON_BROWSER_BACKEND_URL;
  t.after(() => { if (before === undefined) delete process.env.SILICON_BROWSER_BACKEND_URL; else process.env.SILICON_BROWSER_BACKEND_URL = before; });
  const ask = async (backend: string) => {
    process.env.SILICON_BROWSER_BACKEND_URL = backend;
    const headers: Record<string, unknown> = {}, query = { state: 's', code: 'sac_secret' };
    const context = { query, res: { setHeader: (name: string, value: unknown) => { headers[name] = value; } } } as unknown as GetServerSidePropsContext;
    const result = await withEndpoints(context).catch((error: Error) => error);
    assert.deepEqual(query, {}); assert.equal(headers['Cache-Control'], 'no-store');
    return { result, headers };
  };
  for (const backend of ['https://one.example', 'https://two.example']) {
    const { result, headers } = await ask(backend);
    assert.deepEqual(result, { props: { endpoints: { browser_backend_url: backend, accounts_url: 'https://accounts.teamofsilicons.com' } } });
    assert.equal(headers['Content-Security-Policy'], policy(backend)); assert.equal(headers.Link, `<${backend}>; rel=preconnect; crossorigin`);
  }
  const { result, headers } = await ask('http://unsafe.example');
  assert(result instanceof Error); assert.equal(headers['Content-Security-Policy'], policy("'none'"));
});

test('Next.js serves the dashboard, sign-in and redirects, passes nothing on to a backend, and sends the strict policy', async () => {
  const { default: config } = await import('../next.config.mjs');
  assert.equal(config.output, undefined, 'the dashboard needs a server, to read its addresses');
  assert.equal(config.trailingSlash, false, 'the released CLI links to /docs/, which Next.js sends to /docs');
  assert.equal(config.reactStrictMode, true); assert.equal(config.productionBrowserSourceMaps, false); assert.equal(config.poweredByHeader, false);
  assert.deepEqual(config.images, { unoptimized: true });
  assert.equal(config.env, undefined, 'no address is built in');
  assert.deepEqual((await config.rewrites!() as { source: string; destination: string }[]).map(route => [route.source, route.destination]).sort(), [
    ['/auth/callback', '/callback'], ...['/profiles', '/profiles/:path*', '/recordings', '/sessions', '/sessions/:path*', '/settings', '/usage'].map(source => [source, '/app']),
  ]);
  assert.deepEqual((await config.redirects!()).map(route => [route.source, route.destination]), [['/app', '/sessions'], ['/callback', '/sessions']]);
  const sent = (await config.headers!()).flatMap(block => block.headers).filter(header => header.key === 'Content-Security-Policy');
  assert.deepEqual(sent.map(header => header.value), [policy("'none'")], 'public pages may call nothing');
});

test('Vercel builds with the pinned tools, and the build checks what it made', async () => {
  const config = await readJson('../vercel.json'), pkg = await readJson('../package.json');
  assert.deepEqual(Object.keys(config).sort(), ['$schema', 'buildCommand', 'framework', 'git', 'installCommand', 'outputDirectory', 'regions'], 'routes and headers are in next.config.mjs only');
  assert.deepEqual(config.regions, ['bom1'], 'the website runs in Mumbai, next to the backend');
  assert.deepEqual(config.git, { deploymentEnabled: { 'next/pods': false } }, 'every other branch is built');
  assert.equal(config.framework, 'nextjs'); assert.equal(config.outputDirectory, '.next');
  assert.equal(config.buildCommand, `npx --yes ${pkg.packageManager} run build`);
  assert.equal(config.installCommand, `npx --yes ${pkg.packageManager} install --frozen-lockfile`);
  assert.match(pkg.scripts.build, /tsc --noEmit && node publish-docs\.mjs && .*next build --webpack && node scripts\/check-build\.mjs$/);
  assert.match(pkg.scripts.build, /NEXT_TELEMETRY_DISABLED=1/);
  for (const [name, version] of Object.entries({ ...pkg.dependencies, ...pkg.devDependencies })) assert.match(String(version), /^\d+\.\d+\.\d+$/, `${name} must be pinned exactly`);
  assert.equal(pkg.dependencies.next, '16.3.6');
  assert.equal(pkg.engines.node, '24.x', 'Vercel takes its Node version from here');
});

test('boot.js removes one-use secrets, keeps plain anchors, applies the theme, and sends a signed-in visitor to their sessions', async () => {
  const source = await readFile(new URL('../public/boot.js', import.meta.url), 'utf8');
  const run = (href: string, stored: string | null, prefersDark = false, storageThrows = false, saved: Record<string, string> = {}) => {
    const url = new URL(href);
    const calls: unknown[][] = [], replaced: string[] = [], keys = Object.keys(saved);
    const window: Record<string, unknown> = { matchMedia: () => ({ matches: prefersDark }) };
    const root = { attributes: {} as Record<string, string>, style: {}, setAttribute(name: string, value: string) { this.attributes[name] = value; } };
    const context = {
      window, location: { href: url.href, search: url.search, hash: url.hash, pathname: url.pathname, replace: (to: string) => replaced.push(to) }, history: { replaceState: (...args: unknown[]) => calls.push(args) },
      localStorage: { getItem: (key: string) => { if (storageThrows) throw new Error('blocked'); return key === 'silicon-browser:theme' ? stored : saved[key] ?? null; }, key: (index: number) => keys[index], length: keys.length },
      document: { documentElement: root }, Object,
    };
    runInNewContext(source, context);
    return { calls, window, replaced, theme: root.attributes['data-theme'], signedIn: 'data-signed-in' in root.attributes };
  };
  const callback = run('https://browser.teamofsilicons.com/auth/callback?state=s&code=sac_secret', 'dark');
  assert.deepEqual(callback.calls, [[null, '', '/auth/callback']]);
  assert.equal(callback.window.__sbEntry, 'https://browser.teamofsilicons.com/auth/callback?state=s&code=sac_secret');
  assert(!Object.keys(callback.window).includes('__sbEntry'), 'the captured entry URL is not enumerable');
  assert.equal(callback.theme, 'dark');
  const live = run('https://browser.teamofsilicons.com/sessions/s1/live#grant=secret', 'light', true);
  assert.deepEqual(live.calls, [[null, '', '/sessions/s1/live']]);
  assert.equal(live.theme, 'light');
  const plain = run('https://browser.teamofsilicons.com/', null, true);
  assert.deepEqual(plain.calls, []);
  assert.equal(plain.theme, 'dark');
  assert.equal(run('https://browser.teamofsilicons.com/', 'purple').theme, 'light');
  assert.equal(run('https://browser.teamofsilicons.com/', null, true, true).theme, 'dark');

  const site = 'https://browser.teamofsilicons.com';
  assert.deepEqual(run(`${site}/docs/api#errors-and-retries`, null).calls, [], 'an ordinary anchor stays');
  for (const address of ['/docs/api?code=sac_secret', '/#state=s&code=sac_secret', '/sessions/s1/live#secret', '/auth/callback#secret']) assert.deepEqual(run(site + address, null).calls, [[null, '', new URL(site + address).pathname]], address);
  const key = 'silicon-browser:session:v4:https://backend.browser.teamofsilicons.com', active = { [key]: JSON.stringify({ active: 'a/browser', sessions: [] }) };
  assert.deepEqual(run(`${site}/`, null, false, false, active).replaced, ['/sessions']);
  for (const address of ['/#home', '/developers', '/sessions']) { const page = run(site + address, null, false, false, active); assert.deepEqual(page.replaced, [], address); assert(page.signedIn); }
  for (const damaged of [{}, { [key]: 'not json' }, { [key]: JSON.stringify({ active: null, sessions: [] }) }]) { const page = run(`${site}/`, null, false, false, damaged as Record<string, string>); assert.deepEqual(page.replaced, []); assert(!page.signedIn); }
});
