import { useState } from 'react';
import { MonitorPlay } from 'lucide-react';
import { Button } from '@teamofsilicons/silicon-ui/button';
import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import { CopyButton } from '@teamofsilicons/silicon-ui/copy-button';
import { useToastStack } from '@teamofsilicons/silicon-ui/toast-stack';
import { bytes, cost, date, duration, left, traffic } from '@/lib/format';
import { recordingStatusMessage } from '@/lib/recordings';
import type { Session as SessionData } from '@/lib/types';
import { languageName } from '../languages';
import { EndDialog, Facts, Problem, Screen, Section, Status, styles, useNow, usePeople, Waiting } from '../parts';
import * as resources from '../resources';
import { paths } from '../router';
import { useApi, useWorkspace } from '../workspace';
import { RecordingAction, recordingNote } from './Recordings';
import { isLive } from './Sessions';

const parent = { label: 'Sessions', href: paths.sessions };

export function Session({ id }: { id: string }) {
  const known = useWorkspace().cache.get<{ items: SessionData[] }>(resources.sessions().key).data?.items.find(item => item.id === id);
  const { data = known, error, refresh } = useApi(resources.session(id), 10_000);
  if (!data) return <Screen title="Session" parent={parent}>{error ? <Problem error={error} retry={() => void refresh()} what="this session" /> : <Waiting rows={3} label="Loading session" />}</Screen>;
  return <Detail item={data} />;
}

function Detail({ item }: { item: SessionData }) {
  const now = useNow(), person = usePeople(), live = isLive(item, now);
  const [ending, setEnding] = useState(false);
  const { data: profiles } = useApi(resources.profiles());
  const profile = profiles?.items.find(entry => entry.id === item.profile_id);
  const people = [...new Set([item.initiator_id, ...(item.participant_ids ?? [])])];
  return <Screen title={item.name} parent={parent} actions={live && <>
    <Button size="sm" variant="secondary" onClick={() => setEnding(true)}>End session</Button>
    <ButtonLink size="sm" href={paths.live(item.id)}><MonitorPlay size={16} aria-hidden="true" />Watch live</ButtonLink>
  </>}>
    <p className={styles.lead}>{item.description}</p>
    <Facts items={[
      ['Status', live ? <Status tone="live">Live, {left(item.expires_at, now)}</Status> : item.status === 'ended' ? 'Ended' : 'Time ran out'],
      ['Browser', item.profile_id ? <a href={paths.profile(item.profile_id)}>{profile?.name ?? 'Saved profile'}</a> : 'Fresh, nothing kept'],
      ['Started', <>{date(item.started_at)} by {person(item.initiator_id).replace(/^You$/, 'you')}</>],
      live ? ['Ends by', date(item.expires_at)] : ['Browser time', duration(item.usage?.browser_seconds ?? 0)],
      item.location && ['Browses from', item.location.name],
      item.language && ['Language', languageName(item.language)],
      ['People', people.map(person).join(', ')],
      ['Usage', `${cost(item.usage)}${traffic(item.usage) ? `, ${bytes(traffic(item.usage))} of traffic` : ''}`],
      item.end_note && ['Closing note', item.end_note],
    ]} />
    {!live && <Recording id={item.id} />}
    {live && <Section title="Use it from a terminal">
      <p className={styles.hint}>Read the page, click and type from the machine your agent runs on.</p>
      <div className={styles.command}><code>browser run {item.id} "snapshot -i"</code><CopyButton iconOnly variant="plain" value={`browser run ${item.id} "snapshot -i"`} label="Copy command" /></div>
    </Section>}
    <EndSession item={item} open={ending} onOpenChange={setEnding} />
  </Screen>;
}

export function EndSession({ item, open, onOpenChange }: { item: SessionData; open: boolean; onOpenChange: (open: boolean) => void }) {
  const workspace = useWorkspace(), { toast } = useToastStack();
  return <EndDialog open={open} onOpenChange={onOpenChange} title="End this session?" button="End session" label="Closing note" placeholder="What came out of it?"
    description={`The browser closes for everyone.${item.profile_id ? ' Sign-ins are saved in the profile.' : ' Nothing in it is kept, except the recording.'}`}
    task={async note => { await workspace.endSession(item, note); toast({ type: 'success', title: 'Session ended', description: item.name }); }} />;
}

function Recording({ id }: { id: string }) {
  const { data } = useApi(resources.recordings(), 10_000);
  const item = data?.items.find(entry => entry.session_id === id);
  if (!item) return null;
  const note = recordingStatusMessage(item) || recordingNote(item), action = item.status === 'available' && (!!item.briefcase_link || item.storage === 'archived');
  return <Section title="Recording">
    {action && <div><RecordingAction item={item} watch="Watch recording" /></div>}
    {(note || !action) && <p className={styles.hint}>{note || 'This recording is currently unavailable.'}</p>}
  </Section>;
}
