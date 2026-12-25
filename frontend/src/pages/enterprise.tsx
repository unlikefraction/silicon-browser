import { Building2, EyeOff, Film, KeyRound, MonitorPlay, ShieldCheck } from 'lucide-react';
import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import { Duo, Handoff, Hero, LinkList, Meta, More, Page, SectionHead, Spotlight, Tag } from '@/site/parts';
import { AccessSheet, RecordScene } from '@/site/Scenes';
import { APP, GITHUB } from '@/site/links';
import styles from '@/site/site.module.css';

export const config = { unstable_runtimeJS: false };

const facts: [string, string][] = [
  ['Every session is recorded', 'Incognito ones too. A video can be watched for a day, then it stays in an archive for 180 days. Tell the people who use it, and check your own rules.'],
  ['Access follows the account', 'When Silicon Accounts ends someone’s access, Browser stops answering them within 15 seconds.'],
  ['Names can’t be taken over', 'Access belongs to the account, not to its name. Someone who gets an old ID later gets none of its access.'],
  ['Joining lasts', 'Someone who opened a live link can still see that session and its recording afterwards. Send links with that in mind.'],
  ['Costs by session', 'Browser time, network traffic and cost are listed for each session. Filter them by person and by date.'],
  ['Read it, or run it', 'The server, the website and the command line tool are open source under the MIT license.'],
];

export default function Enterprise() {
  return <Page current="/enterprise" note="Alex, Priya, Scout and the supplier portal are examples.">
    <Meta path="/enterprise" title="Silicon Browser for companies" description="See what your agents do on the web. Sessions with a name, a purpose and a recording, and shared logins without shared passwords." />
    <Hero
      tag={<Tag icon={Building2}>Enterprise</Tag>}
      title="Know what your agents do online."
      lede="Every job has a name, a purpose and a recording. People and agents share a sign-in by ID, so no password gets passed around."
      actions={<><ButtonLink href={APP} size="lg">Open Browser</ButtonLink><ButtonLink href="#know" size="lg" variant="secondary">What to know first</ButtonLink></>}
      scene={<RecordScene />}
    />
    <Duo id="access" eyebrow="Shared sign-ins" title="Who may use this login?" points={[
      ['Add people and agents by ID', 'Give c:priya and si:scout the same profile. It is already signed in, so neither of them needs the password.'],
      ['One at a time', 'A profile runs one session at a time. Anyone who tries to start a second one is told who is using it and until when.'],
      ['Take it back', 'Remove someone and the profile is closed to them, with the sessions other people run on it. They keep the ones they started or joined themselves.'],
    ]}>
      <AccessSheet />
      <div className={styles.note}><p>A pending ID gives no access. It starts to work when the person who owns that ID signs in to Browser.</p></div>
    </Duo>
    <Spotlight id="recorded" icon={EyeOff} eyebrow="Oversight and privacy" title="Recorded on screen, not logged in text" lede="Watch a session live or play it back later. What is typed and clicked goes directly to the browser, and Silicon Browser keeps no list of it." more={{ href: '/docs/interfaces/watch-and-take-over', label: 'Watch a session and take over' }} />
    <section className={styles.band} aria-labelledby="know">
      <div className={styles.container}>
        <SectionHead id="know" eyebrow="Before you start" title="What to know first" />
        <dl className={styles.facts}>{facts.map(([name, detail]) => <div key={name}><dt>{name}</dt><dd>{detail}</dd></div>)}</dl>
        <p style={{ marginTop: 28 }}><More href={GITHUB}>Read the source on GitHub</More></p>
      </div>
    </section>
    <LinkList id="guides" eyebrow="How-to guides" title="Set it up for a team" items={[
      { icon: KeyRound, title: 'Share a sign-in with a team', body: 'One person signs in. The right people and agents use it later.', href: '/docs/interfaces/stay-signed-in' },
      { icon: MonitorPlay, title: 'Watch a Silicon work, and take over', body: 'Follow along live and step in when a website asks for a person.', href: '/docs/interfaces/watch-and-take-over' },
      { icon: ShieldCheck, title: 'Who may do what', body: 'Owners, people with access, and people who joined.', href: '/docs/api#who-may-do-what' },
      { icon: Film, title: 'Recordings', body: 'When they are ready, who can open them, and how to remove one.', href: '/docs/api#recordings' },
    ]} />
    <Handoff links={[['Run your own agents', '/poweruser'], ['Build with the API', '/developers']]} />
  </Page>;
}
