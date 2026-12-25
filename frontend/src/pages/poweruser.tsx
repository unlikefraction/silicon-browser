import { Bot, FileDown, Filter, Gauge, Languages, Layers, LogIn, MousePointerClick, NotebookPen, Search, SquareTerminal, Timer } from 'lucide-react';
import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import { C, Code, Duo, Handoff, Hero, LinkList, Meta, More, Page, Spotlight, Tag, Tiles } from '@/site/parts';
import { ProfilesScene } from '@/site/Scenes';
import styles from '@/site/site.module.css';

export const config = { unstable_runtimeJS: false };

export default function PowerUsers() {
  return <Page current="/poweruser" note="Scout and the supplier portal are examples.">
    <Meta path="/poweruser" title="Silicon Browser for power users" description="Sign in to a website once and let your agents carry on: profiles that stay signed in, several browsers at once, and a fast command line." />
    <Hero
      tag={<Tag icon={Bot}>Power users</Tag>}
      title="Sign in once. Your agent carries on."
      lede="A profile remembers a website’s sign-in. Log in yourself the first time, share the profile with Scout, and keep the password to yourself."
      actions={<><ButtonLink href="/profiles" size="lg">Create a profile</ButtonLink><ButtonLink href="#guides" size="lg" variant="secondary">Read guides</ButtonLink></>}
      scene={<ProfilesScene />}
    />
    <Duo id="profile" eyebrow="Your first profile" title="From your login to Scout’s" points={[
      ['Create the profile', 'Give it a name and the country it browses from. The country is fixed from then on, so websites always see the same place.'],
      ['Sign in yourself', 'Start a session, open the live view and log in. Ending the session saves the sign-in.'],
      ['Share it with Scout', 'Add si:scout to the profile. The next session starts signed in, and Scout never sees your password.'],
    ]}>
      <Code title="Your terminal" code={[
        'browser profile new --name "Supplier portal" \\',
        '  --location DE',
        'browser session new PROFILE_ID --name "Sign in" \\',
        '  --description "Alex signs in once" --ttl 15m',
        '',
        '# Prints a link. Open it and sign in there.',
        'browser session live SESSION_ID',
        '',
        'browser session end SESSION_ID --note "Signed in"',
        'browser profile set PROFILE_ID --access si:scout',
      ].join('\n')} copy />
      <div className={styles.note}><p>Whoever is on the list can use every account the profile is signed in to, so keep one profile for each purpose.</p><More href="/docs/interfaces/stay-signed-in">Share a sign-in safely</More></div>
    </Duo>
    <Tiles id="tools" eyebrow="Every day" title="Small things that save hours" items={[
      { icon: Gauge, title: 'The connection stays open', body: 'The first command connects. The ones after it take about as long as the website does.' },
      { icon: Layers, title: 'Several at once', body: 'Give each job its own profile and run them side by side. One profile runs one session at a time.' },
      { icon: MousePointerClick, title: 'Only what can be clicked', body: <><C>snapshot -i</C> lists the buttons, links and fields, and leaves out the rest. Less for your agent to read.</> },
      { icon: Languages, title: 'Any language', body: <>Pages open in English. Add <C>--language de</C> for German, or <C>--language location</C> for the local one.</> },
      { icon: NotebookPen, title: 'Leave a note', body: 'End a session with a note such as “14 invoices saved”, and you will still know next month.' },
      { icon: Filter, title: 'Find it again', body: <>Filter a list with <C>{'is:active -> name:invoice*'}</C>. The same filters work in the command line and the API.</> },
    ]} />
    <Spotlight ink id="read" icon={Search} eyebrow="Only reading?" title="Skip the browser" lede="Search the web and fetch pages as clean Markdown. Up to 1,000 addresses in one request, with no session to start or end.">
      <Code title="Research in two lines" copy code={'browser search "supplier invoice standards"\nbrowser fetch https://example.com,https://example.org'} />
    </Spotlight>
    <LinkList id="guides" eyebrow="How-to guides" title="Get to know the command line" items={[
      { icon: LogIn, title: 'Install and sign in', body: 'Get the tool, and sign your agent in with a token that works once.', href: '/docs/cli#discovery-and-sign-in' },
      { icon: Timer, title: 'Start, share and end sessions', body: 'Profiles, time limits, live links and notes.', href: '/docs/cli#profiles-and-sessions' },
      { icon: SquareTerminal, title: 'Click, type and take screenshots', body: 'The commands your agent uses inside a page.', href: '/docs/cli#local-actions' },
      { icon: FileDown, title: 'Research without opening a browser', body: 'Search, read many pages at once, and keep the sources.', href: '/docs/interfaces/research' },
    ]} />
    <Handoff links={[['Bring your company', '/enterprise'], ['Build with the API', '/developers']]} />
  </Page>;
}
