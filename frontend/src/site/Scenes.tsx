// Pictures of the product for the public pages. Names in them are examples.
import { Bot, Film, KeyRound, MapPin, MousePointer2, UserRound, UsersRound } from 'lucide-react';
import { Vignette } from './parts';
import styles from './site.module.css';

function Pointer({ name }: { name: string }) {
  return <div className={styles.cursor}><MousePointer2 size={20} fill="currentColor" strokeWidth={1.5} /><span><b>{name}</b></span></div>;
}

function ProfilePass({ name, place, shared }: { name: string; place: string; shared: string }) {
  return <div className={styles.pass}>
    <div className={styles.passHead}><KeyRound size={14} />Profile<i /></div>
    <strong>{name}</strong>
    <p className={styles.passLine}>{shared}</p>
    <div className={styles.passFoot}><MapPin size={14} /><span>{place}</span><span className={styles.ok}>Signed in</span></div>
  </div>;
}

function RecordingPass({ name, length, status }: { name: string; length: string; status: string }) {
  return <div className={styles.pass}>
    <div className={styles.passHead}><Film size={14} />Recording<i /></div>
    <strong>{name}</strong>
    <p className={styles.passLine}>Started by <code>si:scout</code></p>
    <div className={styles.passFoot}><span>{length}</span><span className={styles.ok}>{status}</span></div>
  </div>;
}

/** Home: an agent at work in a live browser, with its profile and its recording behind. */
export function LiveScene() {
  return <>
    <Vignette className={styles.behindLeft} label="A profile called Supplier portal, signed in, shared with si:scout"><ProfilePass name="Supplier portal" place="Germany" shared="Shared with si:scout" /></Vignette>
    <Vignette className={styles.window} label="A live browser session. Scout, an AI agent, is downloading an invoice from a supplier’s website.">
      <div className={styles.chrome}>
        <span className={styles.dots}><i /><i /><i /></span>
        <span className={styles.address}>portal.northwind.example/invoices</span>
        <span className={styles.livePill}>Live</span>
      </div>
      <div className={styles.screen}>
        <strong>Invoices</strong>
        <div className={styles.lines}>
          {[['NW-2041', 'October', '€ 1,240.00'], ['NW-2057', 'November', '€ 980.50'], ['NW-2068', 'December', '€ 1,310.00']].map(([id, month, amount], index) => <div className={styles.line} key={id} data-hot={index === 2 || undefined}>
            <span>{id}</span><span>{month}</span><span>{amount}</span><span className={styles.fakeButton}>Download</span>
          </div>)}
        </div>
        <Pointer name="Scout" />
      </div>
    </Vignette>
    <Vignette className={styles.behindRight} label="The recording of the session, ready to watch"><RecordingPass name="Download invoices" length="12:41" status="Ready" /></Vignette>
  </>;
}

/** Power users: two profiles, each with its own sign-in and place. */
export function ProfilesScene() {
  return <Vignette label="Two profiles. Supplier portal browses from Germany and is shared with si:scout. Research browses from the United States and is private.">
    <div className={styles.pair}>
      <ProfilePass name="Supplier portal" place="Germany" shared="Shared with si:scout" />
      <ProfilePass name="Research" place="United States" shared="Only you" />
    </div>
  </Vignette>;
}

/** Enterprise: what a finished job leaves behind. */
export function RecordScene() {
  return <Vignette label="A finished session called Download invoices, started by si:scout, with the note “14 invoices saved”, and its recording.">
    <div className={styles.pair}>
      <div className={styles.pass}>
        <div className={styles.passHead}><Bot size={14} />Session<i /></div>
        <strong>Download invoices</strong>
        <p className={styles.passLine}>Started by <code>si:scout</code></p>
        <div className={styles.passFoot}><span>14 invoices saved</span><span>Ended</span></div>
      </div>
      <RecordingPass name="Download invoices" length="12:41" status="Ready" />
    </div>
  </Vignette>;
}

/** Home: what is running, and who started it. */
export function SessionsSheet() {
  const rows = [
    ['Download invoices', 'si:scout · 18 min left', 'Live'],
    ['Renew the domain', 'c:alex · 4 min left', 'Live'],
    ['Compare three shops', 'si:scout · Ended', '12:41'],
  ] as const;
  return <Vignette className={styles.sheet} label="A list of sessions: two are live, one has ended and has a recording.">
    <div className={styles.sheetHead}>Sessions<small>2 running</small></div>
    {rows.map(([name, detail, state]) => <div className={styles.row} key={name}>
      {detail.startsWith('si:') ? <Bot /> : <UserRound />}
      <div><b>{name}</b><span>{detail}</span></div>
      <span className={state === 'Live' ? styles.livePill : undefined}>{state}</span>
    </div>)}
  </Vignette>;
}

/** Enterprise: who may use a shared sign-in. */
export function AccessSheet() {
  const rows = [
    ['c:alex', 'Owner', '', UserRound],
    ['c:priya', 'Can use this profile', 'Remove', UserRound],
    ['si:scout', 'Can use this profile', 'Remove', Bot],
    ['c:newhire', 'Pending: no access yet', 'Remove', UsersRound],
  ] as const;
  return <Vignette className={styles.sheet} label="The access list of a profile: its owner c:alex, c:priya and si:scout, and c:newhire who is still pending.">
    <div className={styles.sheetHead}>Supplier portal<small>Access</small></div>
    {rows.map(([id, detail, action, Icon]) => <div className={styles.row} key={id}>
      <Icon /><div><b>{id}</b><span>{detail}</span></div>
      {action && <span className={styles.fakeButton}>{action}</span>}
    </div>)}
  </Vignette>;
}
