import { Archive, CirclePlay, Film } from 'lucide-react';
import { Button } from '@teamofsilicons/silicon-ui/button';
import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import { ConfirmMorph } from '@teamofsilicons/silicon-ui/confirm-morph';
import { EmptyState } from '@teamofsilicons/silicon-ui/empty-state';
import { useToastStack } from '@teamofsilicons/silicon-ui/toast-stack';
import { safeHttps } from '@/lib/api';
import { bytes, date, duration } from '@/lib/format';
import { playsHere, recordingStatusMessage } from '@/lib/recordings';
import type { List, Recording } from '@/lib/types';
import { Failure, Problem, Screen, Status, styles, useAction, Waiting } from '../parts';
import * as resources from '../resources';
import { paths } from '../router';
import { message, useApi, useWorkspace, useWorkspaceState } from '../workspace';

const waiting = (data?: List<Recording>) => !!data?.items.some(item => item.status === 'pending');

export function Recordings() {
  const workspace = useWorkspace(), list = resources.recordings();
  const pending = waiting(workspace.cache.get<List<Recording>>(list.key).data);
  const { data, error, refresh } = useApi(list, pending ? 10_000 : 60_000);
  const more = useAction(() => resources.loadMore(workspace.cache, workspace.api, '/recordings', '', list.key));
  const items = data?.items.filter(item => item.status !== 'trashed');
  return <Screen title="Recordings">
    {items?.length ? <>
      <ul className={styles.list} aria-label="Recordings">{items.map(item => <RecordingRow key={item.session_id} item={item} />)}</ul>
      {data?.next_cursor && <div className={styles.more}><Button variant="secondary" loading={more.pending} onClick={() => void more.run()}>Load more</Button></div>}
      <Failure error={more.error} />
    </>
      : error && !data ? <Problem error={error} retry={() => void refresh()} what="your recordings" />
      : !data ? <Waiting label="Loading recordings" />
      : <EmptyState icon={<Film size={20} />} title="No recordings yet" description="Every session is recorded. The video shows up here after the session ends. You can watch it for a day, then it moves to an archive." />}
  </Screen>;
}

/** What someone can do with a recording now: watch it, or ask for it back from the archive. */
export function RecordingAction({ item, size, watch = 'Watch' }: { item: Recording; size?: 'sm'; watch?: string }) {
  const workspace = useWorkspace(), { toast } = useToastStack();
  const request = useAction(() => workspace.requestRecording(item).then(
    () => { toast({ type: 'success', title: 'Asked for the recording', description: 'You can watch it here within 2 days.' }); },
    error => { toast({ type: 'error', title: 'Could not ask for it', description: message(error) }); throw error; }));
  const url = item.status === 'available' ? safeHttps(item.briefcase_link) : null;
  if (url) return <ButtonLink size={size} variant="secondary" href={url} target="_blank" rel="noopener noreferrer" aria-label={`Watch ${item.session_name}`}><CirclePlay size={16} aria-hidden="true" />{watch}</ButtonLink>;
  if (item.status === 'available' && item.storage === 'archived') return <Button size={size} variant="secondary" loading={request.pending} onClick={() => void request.run()} aria-label={`Get ${item.session_name} back`}><Archive size={16} aria-hidden="true" />Get it back</Button>;
  return null;
}

/** A sentence about a recording which can be watched now. */
export function recordingNote(item: Recording): string {
  if (item.status !== 'available' || !item.briefcase_link) return '';
  if (!playsHere(item)) return 'This browser can’t play it. Chrome, Edge and Firefox can.';
  return item.ready_until ? `You can watch it until ${date(item.ready_until)}. Then it moves to the archive.` : '';
}

const STATES: Record<string, ['wait' | 'off', string]> = { pending: ['wait', 'Getting ready'], requested: ['wait', 'On its way'], archived: ['off', 'In the archive'] };

function RecordingRow({ item }: { item: Recording }) {
  const workspace = useWorkspace(), { auth } = useWorkspaceState(), { toast } = useToastStack();
  const note = recordingStatusMessage(item) || (playsHere(item) ? '' : recordingNote(item));
  const [tone, state] = STATES[item.status === 'available' ? item.storage ?? '' : item.status] ?? ['off', 'Unavailable'];
  return <li className={styles.recording}>
    <span className={styles.tile}><Film size={18} aria-hidden="true" /></span>
    <span className={styles.what}><a href={paths.session(item.session_id)}><strong>{item.session_name}</strong></a><span>{note || item.session_description}</span></span>
    <span className={styles.who}>{date(item.created_at)}</span>
    <span className={styles.when}>{item.status === 'available' && item.briefcase_link ? <span>{duration(item.duration_seconds)}{item.size_bytes ? `, ${bytes(item.size_bytes)}` : ''}</span> : <Status tone={tone}>{state}</Status>}</span>
    <span className={styles.tools}>
      <RecordingAction item={item} size="sm" />
      {item.owner_id === auth?.identity.id && <ConfirmMorph label="Hide" prompt="Hide it for good?" confirmLabel="Hide" pendingLabel="Hiding" doneLabel="Hidden" onConfirm={() => workspace.hideRecording(item).then(() => { toast({ type: 'success', title: 'Recording hidden', description: item.session_name }); }, error => { toast({ type: 'error', title: 'Could not hide it', description: message(error) }); throw error; })} />}
    </span>
  </li>;
}
