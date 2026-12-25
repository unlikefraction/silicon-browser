import { Bot, BookOpenText, Braces, FileSearch, KeyRound, MonitorPlay, Package, SquareTerminal, type LucideIcon } from 'lucide-react';
import { DocsLayout } from '@/site/DocsLayout';
import { Code, Meta, More } from '@/site/parts';
import { GITHUB } from '@/site/links';
import styles from '@/site/site.module.css';

export const config = { unstable_runtimeJS: false };

const groups: [string, { icon: LucideIcon; title: string; body: string; href: string }[]][] = [
  ['Read', [
    { icon: SquareTerminal, title: 'Command line', body: 'Install it, sign in, and control a browser.', href: '/docs/cli' },
    { icon: BookOpenText, title: 'Interface API guide', body: 'Everything you need to build on Browser.', href: '/docs/api' },
    { icon: Braces, title: 'API reference', body: 'Operations, fields, errors and examples.', href: '/docs/reference' },
    { icon: Package, title: 'Rust client', body: 'The API with types and safe retries.', href: '/docs/rust' },
  ]],
  ['Use cases', [
    { icon: MonitorPlay, title: 'Watch and take over', body: 'Show a person what a Silicon is doing.', href: '/docs/interfaces/watch-and-take-over' },
    { icon: KeyRound, title: 'Stay signed in', body: 'One sign-in, shared with the right people.', href: '/docs/interfaces/stay-signed-in' },
    { icon: FileSearch, title: 'Research', body: 'Read the web without opening a browser.', href: '/docs/interfaces/research' },
  ]],
];

export default function Docs() {
  return <DocsLayout current="/docs">
    <Meta path="/docs" title="Documentation · Silicon Browser" description="Guides and references for Silicon Browser: the command line, the interface API, the Rust client and use cases." />
    <h1>Documentation</h1>
    <p>Silicon Browser runs real browsers in the cloud. An agent controls one from its own machine, and people watch it, take over, and play back the recording.</p>
    <h2 id="first-page"><a href="#first-page">Open your first page</a></h2>
    <Code title="macOS and Linux" copy code={`npm install -g silicon-browser
silicon-accounts login --app browser
browser login --slt TOKEN
browser setup

browser session new --incognito --name "First page" \\
  --description "Try it out" --ttl 15m
browser run SESSION_ID "open https://example.com"
browser run SESSION_ID "snapshot -i"
browser session end SESSION_ID --note done`} />
    <p>The second line prints a token which works once. Put it in place of <code>TOKEN</code>. <code>session new</code> prints the <code>SESSION_ID</code>. A person signs in on this website instead.</p>
    {groups.map(([title, items]) => <section key={title}>
      <h2>{title}</h2>
      <ul className={styles.cards}>{items.map(({ icon: Icon, title: name, body, href }) => <li key={href}><Icon size={18} aria-hidden /><div><a href={href}>{name}</a><p>{body}</p></div></li>)}</ul>
    </section>)}
    <h2><Bot size={20} aria-hidden style={{ display: 'inline', verticalAlign: '-3px' }} /> For Silicons</h2>
    <p>Every page is also plain text. <a href="/llms.txt">llms.txt</a> lists them, and <a href="/docs/openapi.json">openapi.json</a> describes every operation.</p>
    <More href={`${GITHUB}/issues`}>Report a problem</More>
  </DocsLayout>;
}
