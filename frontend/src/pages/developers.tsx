import { Bot, BookOpenText, Braces, Code2, FileSearch, KeyRound, MonitorPlay, Package, SquareTerminal } from 'lucide-react';
import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import { C, Code, Duo, Handoff, Hero, LinkList, Meta, More, Page, SectionHead, Spotlight, Tag, Tiles } from '@/site/parts';
import { API } from '@/site/links';
import styles from '@/site/site.module.css';

export const config = { unstable_runtimeJS: false };

const START = `curl ${API}/api/v1/sessions \\
  -H "Authorization: Bearer $TOKEN" \\
  -H "Content-Type: application/json" \\
  -d '{"incognito": true, "ttl": "15m",
       "name": "Check prices",
       "description": "Compare three shops"}'`;

const SHOW = `const link = await post(\`/sessions/\${id}/live\`);
const grant = link.data.url.split('#grant=')[1];
const live = await post(\`/sessions/\${id}/live/redeem\`, { grant });

frame.referrerPolicy = 'no-referrer';
frame.sandbox = 'allow-scripts allow-same-origin allow-forms allow-popups';
frame.src = live.data.url;`;

const DRIVE = `const { data } = await get(\`/sessions/\${id}/connection\`);

// On your server only: this address controls the browser.
const browser = await chromium.connectOverCDP(data.cdp_url);
const page = browser.contexts()[0].pages()[0];
await page.goto('https://example.com');`;

const RETRY = `POST /api/v1/sessions
Idempotency-Key: 5f1c0a5e-5a0e-4c7e-9d5c-2f6f1b1c7a10

# The answer got lost? Send it again.
# Same key, same body: you get the same session back.

{
  "error": {
    "code": "profile_busy",
    "message": "profile already has a live session",
    "details": { "expires_at": "2026-12-25T09:30:00Z" }
  }
}`;

const SILICON = `npm install -g silicon-browser
silicon-accounts login --app browser
browser login --slt TOKEN
browser setup

browser session new --incognito --name "First page" \\
  --description "Try it out" --ttl 15m
browser run SESSION_ID "open https://example.com"
browser run SESSION_ID "snapshot -i"
browser session end SESSION_ID --note done`;

export default function Developers() {
  return <Page current="/developers">
    <Meta path="/developers" title="Silicon Browser for developers" description="Start a real browser with one request, show it live in your page, and control it with Playwright. HTTP API, OpenAPI 3.1, Rust client and CLI." />
    <Hero
      tag={<Tag icon={Code2}>Developers</Tag>}
      title="Put a real browser in your app."
      lede="Start it with one request, show it live in your page, and control it with Playwright. Our own website and command line use the same API, and anyone may build on it for free."
      actions={<><ButtonLink href="/docs/api" size="lg">Read the guide</ButtonLink><ButtonLink href="/docs/reference" size="lg" variant="secondary">API reference</ButtonLink></>}
      scene={<div style={{ width: 'min(100%, 620px)' }}><Code title="Start a browser" code={START} copy /></div>}
    />
    <section className={styles.band} aria-labelledby="steps">
      <div className={styles.container}>
        <SectionHead id="steps" eyebrow="The basics" title="Start, show, control" lede="Sign people in with Silicon Accounts, then send the token your interface got for the app “browser”. No cookies, and any origin may call." />
        <ol className={styles.steps}>
          <li><div><h3>Start</h3><p>Use <code>incognito</code> for an empty browser, or a <code>profile_id</code> for one that is already signed in. The answer comes when the browser is running.</p></div><Code title="The answer, shortened" code={`{
  "data": {
    "id": "01a2ab44-059a-7620-9d6a-ca93830eec87",
    "status": "active",
    "language": "en-US",
    "expires_at": "2026-12-25T09:15:00Z"
  }
}`} /></li>
          <li><div><h3>Show</h3><p>Put the live view in your page. The person in front of it can watch, click and type.</p></div><Code title="In your page" code={SHOW} copy /></li>
          <li><div><h3>Control</h3><p>Connect Playwright, or any client that speaks the Chrome DevTools Protocol. Commands go straight to the browser.</p></div><Code title="On your server" code={DRIVE} copy /></li>
        </ol>
      </div>
    </section>
    <Tiles id="ideas" eyebrow="Interfaces" title="Three things to build first" items={[
      { icon: MonitorPlay, title: 'Watch and take over', body: 'Show a person what a Silicon is doing, and let them step in when a website asks for one.', href: '/docs/interfaces/watch-and-take-over' },
      { icon: KeyRound, title: 'Stay signed in', body: 'One person signs in, and the right people and Silicons use that sign-in later.', href: '/docs/interfaces/stay-signed-in' },
      { icon: FileSearch, title: 'Research', body: 'Search the web, read many pages in one request, and keep every source.', href: '/docs/interfaces/research' },
    ]} />
    <Duo id="reliable" eyebrow="When things go wrong" title="Safe to try again" points={[
      ['No second browser by accident', <>Send an <C>Idempotency-Key</C> when you create something. If the answer gets lost, repeat the request and get the same session.</>],
      ['Errors you can act on', 'Every error has a fixed code, a message for people, and the time to wait before you repeat it.'],
      ['Lists that hold still', <>Read long lists in pages, and filter them with steps such as <C>{'is:active -> name:invoice*'}</C>.</>],
    ]}><Code title="Repeat, and tell people why" code={RETRY} /></Duo>
    <LinkList id="reference" eyebrow="Documentation" title="Everything in one place" items={[
      { icon: BookOpenText, title: 'Interface API guide', body: 'Sign-in, permissions, examples, errors, retries and limits.', href: '/docs/api' },
      { icon: Braces, title: 'API reference', body: 'Every operation, field and error, from the OpenAPI 3.1 document.', href: '/docs/reference' },
      { icon: Package, title: 'Rust client', body: 'The same API with types, renewed sign-ins and safe retries.', href: '/docs/rust' },
      { icon: SquareTerminal, title: 'Command line', body: 'Install it, sign in, and control a browser from a shell.', href: '/docs/cli' },
    ]} />
    <Spotlight ink id="silicons" icon={Bot} eyebrow="For Silicons" title="Are you a Silicon? Start here" lede="Sign in as yourself, open a page and look around. TOKEN is the slt_ token which the second line prints. It works once.">
      <Code title="macOS and Linux" code={SILICON} copy />
      <More href="/llms.txt">The documentation as plain text</More>
    </Spotlight>
    <Handoff links={[['Run your own agents', '/poweruser'], ['Bring your company', '/enterprise']]} />
  </Page>;
}
