import { CirclePlay, Film } from 'lucide-react';
import { Button } from '@teamofsilicons/silicon-ui/button';
import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import { ConfirmMorph } from '@teamofsilicons/silicon-ui/confirm-morph';
import { EmptyState } from '@teamofsilicons/silicon-ui/empty-state';
import { useToastStack } from '@teamofsilicons/silicon-ui/toast-stack';
import { safeHttps } from '@/lib/api';
import { bytes, date, duration } from '@/lib/format';
import { recordingStatusMessage } from '@/lib/recordings';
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
      : <EmptyState icon={<Film size={20} />} title="No recordings yet" description="Every session is recorded. The video shows up here after the session ends." />}
  </Screen>;
}

function RecordingRow({ item }: { item: Recording }) {
  const workspace = useWorkspace(), { auth } = useWorkspaceState(), { toast } = useToastStack();
  const url = item.status === 'available' ? safeHttps(item.briefcase_link) : null, note = recordingStatusMessage(item);
  return <li className={styles.recording}>
    <span className={styles.tile}><Film size={18} aria-hidden="true" /></span>
    <span className={styles.what}><a href={paths.session(item.session_id)}><strong>{item.session_name}</strong></a><span>{note || item.session_description}</span></span>
    <span className={styles.who}>{date(item.created_at)}</span>
    <span className={styles.when}>{url ? <span>{duration(item.duration_seconds)}{item.size_bytes ? `, ${bytes(item.size_bytes)}` : ''}</span> : <Status tone={item.status === 'pending' ? 'wait' : 'off'}>{item.status === 'pending' ? 'Getting ready' : 'Unavailable'}</Status>}</span>
    <span className={styles.tools}>
      {url && <ButtonLink size="sm" variant="secondary" href={url} target="_blank" rel="noopener noreferrer" aria-label={`Watch ${item.session_name}`}><CirclePlay size={16} aria-hidden="true" />Watch</ButtonLink>}
      {item.owner_id === auth?.identity.id && <ConfirmMorph label="Hide" prompt="Hide it for good?" confirmLabel="Hide" pendingLabel="Hiding" doneLabel="Hidden" onConfirm={() => workspace.hideRecording(item).then(() => { toast({ type: 'success', title: 'Recording hidden', description: item.session_name }); }, error => { toast({ type: 'error', title: 'Could not hide it', description: message(error) }); throw error; })} />}
    </span>
  </li>;
}
