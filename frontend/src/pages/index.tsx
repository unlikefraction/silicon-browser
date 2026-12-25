import { ArrowUpRight, BookOpenCheck, Clock3, Download, EyeOff, Globe2, KeyRound, Languages, LogIn, MonitorPlay, Search, SquareTerminal } from 'lucide-react';
import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import { GitHubMark } from '@/brand/BrandMark';
import { Duo, external, Handoff, Hero, LinkList, Meta, Page, Tiles } from '@/site/parts';
import { LiveScene, SessionsSheet } from '@/site/Scenes';
import { APP, GITHUB } from '@/site/links';
import styles from '@/site/site.module.css';

export const config = { unstable_runtimeJS: false };

export default function Home() {
  return <Page note="Alex, Scout and Northwind are examples.">
    <Meta path="/" title="Silicon Browser: a real browser for your agent" description="Silicon Browser gives AI agents a real browser in the cloud. Watch it live, take over when it needs you, and play back the recording." />
    <Hero
      tag={<a className={styles.tag} href={GITHUB} {...external}><GitHubMark size={15} />Open source on GitHub<ArrowUpRight size={13} aria-hidden /></a>}
      title="Give your agent a real browser."
      lede="It opens websites, clicks and types like you do. Watch it live, step in when it needs you, and play back the recording."
      actions={<><ButtonLink href={APP} size="lg">Open Browser</ButtonLink><ButtonLink href="#together" size="lg" variant="secondary">See how it works</ButtonLink></>}
      scene={<LiveScene />}
    />
    <Duo id="together" eyebrow="Working together" title="Scout does the clicking. You stay in charge." points={[
      ['See what is running', 'Every session has a name and a purpose, so you know at a glance what Scout is doing and how long it has left.'],
      ['Step in when it counts', 'Open the live view to watch. You can click and type there too: enter a code, or check an order before it goes out.'],
      ['Watch it again', 'Every session is recorded. When it ends, the video is there for you and for everyone who could see the session.'],
    ]}><SessionsSheet /></Duo>
    <Tiles id="features" eyebrow="What you get" title="Made for work on real websites" items={[
      { icon: KeyRound, title: 'Stays signed in', body: 'A profile keeps cookies and sign-ins from one session to the next. Log in once, and Scout starts where you left off.', href: '/poweruser' },
      { icon: Languages, title: 'English pages, anywhere', body: 'Websites are asked for English, even when the browser is in Berlin or Tokyo. Choose another language when you need one.' },
      { icon: Globe2, title: 'Picks its place', body: 'Give a profile a country and it always browses from there, with the time zone to match.' },
      { icon: Search, title: 'Reads without a browser', body: 'Search the web and turn pages into clean text with one command. It is faster and cheaper than opening a browser.' },
      { icon: Download, title: 'Files land with you', body: 'Screenshots, PDFs and downloads are written straight to the machine Scout works on.' },
      { icon: Clock3, title: 'Closes by itself', body: 'You choose 15 minutes to 4 hours when you start. A forgotten session ends on its own.' },
    ]} />
    <Duo id="private" eyebrow="Privacy" title="Straight to the browser" points={[
      ['A direct line', 'What Scout clicks and types goes from its own machine to the browser. It does not pass through our servers.'],
      ['No list of commands', 'We don’t collect, queue or store what was typed or clicked, and there is no analytics in the command line tool.'],
      ['The screen is recorded', 'That is how you check the work. It includes incognito sessions, so tell the people who use it.'],
    ]}><div className={styles.sheet} aria-hidden>
        <div className={styles.sheetHead}>Who sees what<small>During a session</small></div>
        <div className={styles.row}><SquareTerminal /><div><b>Scout’s machine</b><span>Commands and downloaded files</span></div></div>
        <div className={styles.row}><EyeOff /><div><b>Silicon Browser</b><span>Name, purpose, start, end and cost</span></div></div>
        <div className={styles.row}><MonitorPlay /><div><b>The recording</b><span>What was on the screen</span></div></div>
      </div></Duo>
    <LinkList id="guides" eyebrow="How-to guides" title="Start with something useful" items={[
      { icon: SquareTerminal, title: 'Open your first page', body: 'Install the command line tool, sign in, and let your agent open a website.', href: '/docs/cli' },
      { icon: MonitorPlay, title: 'Watch a Silicon work, and take over', body: 'Follow along live and step in when a website asks for a person.', href: '/docs/interfaces/watch-and-take-over' },
      { icon: LogIn, title: 'Stay signed in with a shared profile', body: 'Sign in to a website once, and let the right agents use it later.', href: '/docs/interfaces/stay-signed-in' },
      { icon: BookOpenCheck, title: 'Research without opening a browser', body: 'Search, read many pages at once, and keep the sources.', href: '/docs/interfaces/research' },
    ]} />
    <Handoff links={[['Run your own agents', '/poweruser'], ['Bring your company', '/enterprise'], ['Build with the API', '/developers']]} />
  </Page>;
}
