import { useDeferredValue, useEffect, useMemo, useState } from 'react';
import { AppWindow, Fingerprint, Plus } from 'lucide-react';
import { Button } from '@teamofsilicons/silicon-ui/button';
import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import { EmptyState } from '@teamofsilicons/silicon-ui/empty-state';
import { SearchField } from '@teamofsilicons/silicon-ui/search-field';
import SegmentedControl from '@teamofsilicons/silicon-ui/segmented-control';
import { date, duration, left } from '@/lib/format';
import type { Session } from '@/lib/types';
import { Failure, Problem, Screen, Status, styles, useAction, useNow, usePeople, Waiting } from '../parts';
import * as resources from '../resources';
import { paths } from '../router';
import { useApi, useWorkspace } from '../workspace';

type View = 'all' | 'live' | 'mine';
const steps: Record<View, string> = { all: '', live: 'is:active', mine: 'is:mine' };
/** Remembered while the page is open, so coming back from a session returns to the same list. */
let lastView: View = 'all';

/** Time that has run out counts as over, even before the server's next check. */
export const isLive = (item: Session, now = Date.now()) => item.status === 'active' && Date.parse(item.expires_at) > now;

export function Sessions() {
  const workspace = useWorkspace(), now = useNow();
  const [view, setView] = useState<View>(lastView), [search, setSearch] = useState('');
  const query = useDeferredValue(search.trim().toLowerCase()), asked = useSettled(query);
  const all = useApi(resources.sessions(), 15_000);
  // With every session here, tabs and search answer at once. Otherwise the server looks through the ones not loaded yet.
  const complete = !!all.data && !all.data.next_cursor;
  const filter = [steps[view], asked && `name:*${asked.replaceAll('->', ' ')}*`].filter(Boolean).join(' -> ');
  const remote = useApi(!complete && all.data && filter ? resources.sessions(filter) : null, 15_000);
  const source = complete || !filter ? all : remote;
  const items = useMemo(() => (source.data ?? all.data)?.items.filter(item =>
    (view === 'all' || (view === 'live' ? isLive(item, now) : workspace.isIn(item))) && (!query || `${item.name} ${complete ? item.description : ''}`.toLowerCase().includes(query))), [source.data, all.data, view, query, complete, now, workspace]);
  const more = useAction(() => resources.loadMore(workspace.cache, workspace.api, '/sessions', filter && !complete ? filter : '', resources.sessions(complete ? '' : filter).key));
  const live = all.data?.items.filter(item => isLive(item, now)).length ?? 0;

  return <Screen title="Sessions" actions={<ButtonLink href={paths.newSession} size="sm"><Plus size={16} aria-hidden="true" />New session</ButtonLink>}>
    <div className={styles.toolbar}>
      <SegmentedControl label="Show" value={view} onValueChange={value => { lastView = value as View; setView(value as View); }}
        options={[{ value: 'all', label: 'All' }, { value: 'live', label: live ? `Live ${live}` : 'Live' }, { value: 'mine', label: 'Mine' }]} />
      <SearchField label="Find a session" hideLabel placeholder="Find a session" value={search} onValueChange={setSearch} />
    </div>
    {items?.length ? <>
      <ul className={styles.list} aria-label="Sessions">{items.map(item => <SessionRow key={item.id} item={item} now={now} />)}</ul>
      {source.data?.next_cursor && <div className={styles.more}><Button variant="secondary" loading={more.pending} onClick={() => void more.run()}>Load more</Button></div>}
      <Failure error={more.error} />
    </>
      : all.error && !all.data ? <Problem error={all.error} retry={() => void all.refresh()} what="your sessions" />
      : !items || source.waiting ? <Waiting label="Loading sessions" />
      : query || view !== 'all' ? <EmptyState title={query ? 'No match' : view === 'live' ? 'Nothing is running' : 'None of yours yet'}
        description={query ? `No session is called “${search.trim()}”.` : view === 'live' ? 'Sessions show up here while their browser is open.' : 'Sessions you start or join show up here.'} />
      : <EmptyState icon={<AppWindow size={20} />} title="No sessions yet" description="Start a browser here, or let your Silicon start one. Every session is listed on this page."
        action={<ButtonLink href={paths.newSession}>Start a session</ButtonLink>} />}
  </Screen>;
}

function SessionRow({ item, now }: { item: Session; now: number }) {
  const person = usePeople(), live = isLive(item, now);
  return <li><a className={styles.row} href={paths.session(item.id)}>
    <span className={styles.tile}>{item.profile_id ? <Fingerprint size={18} aria-hidden="true" /> : <AppWindow size={18} aria-hidden="true" />}</span>
    <span className={styles.what}><strong>{item.name}</strong><span>{item.description}</span></span>
    <span className={styles.who}>{person(item.initiator_id)}</span>
    <span className={styles.when}>{live ? <><Status tone="live">Live</Status><span>{left(item.expires_at, now)}</span></>
      : <><span>{date(item.started_at)}</span><span>{duration(item.usage?.browser_seconds ?? 0)}</span></>}</span>
  </a></li>;
}
/** A value once it has stopped changing, so typing does not send a request per letter. */
function useSettled(value: string) {
  const [settled, set] = useState(value);
  useEffect(() => { const wait = setTimeout(() => set(value), 220); return () => clearTimeout(wait); }, [value]);
  return settled;
}
