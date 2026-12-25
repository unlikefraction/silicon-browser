// What every dashboard page is made of: the bar and column, lists, facts, states, and one way to run a change.
import { useCallback, useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from 'react';
import { TriangleAlert } from 'lucide-react';
import { Button } from '@teamofsilicons/silicon-ui/button';
import { Dialog, DialogContent } from '@teamofsilicons/silicon-ui/dialog';
import { EmptyState } from '@teamofsilicons/silicon-ui/empty-state';
import { PageBar } from '@teamofsilicons/silicon-ui/page-bar';
import { Textarea } from '@teamofsilicons/silicon-ui/textarea';
import { ApiError } from '@/lib/api';
import * as resources from './resources';
import { message, useApi, useWorkspaceState } from './workspace';
import styles from './app.module.css';

export { styles };

export function Screen({ title, name, parent, actions, wide, children }: { title: ReactNode; /** For the window's title, when `title` is not plain text. */ name?: string; parent?: { label: string; href: string }; actions?: ReactNode; wide?: boolean; children: ReactNode }) {
  const label = name ?? (typeof title === 'string' ? title : 'Browser');
  useEffect(() => { document.title = `${label} · Silicon Browser`; }, [label]);
  return <>
    <PageBar title={title} parent={parent} actions={actions} />
    <div className={styles.column} data-wide={wide || undefined}>{children}</div>
  </>;
}

/** Placeholder rows in the shape of the list that is coming. */
export function Waiting({ rows = 4, label = 'Loading' }: { rows?: number; label?: string }) {
  return <div className={styles.list} role="status" aria-label={label} aria-busy="true">
    {Array.from({ length: rows }, (_, index) => <div key={index} className={styles.ghost}><i /><span><b /><b /></span></div>)}
  </div>;
}
/** Something could not be read. Says what to do, and never replaces what is already on screen. */
export function Problem({ error, retry, what = 'this page' }: { error: unknown; retry: () => void; what?: string }) {
  const gone = error instanceof ApiError && error.status === 404;
  return <EmptyState icon={<TriangleAlert size={20} />} title={gone ? 'Not found' : `Could not load ${what}`}
    description={gone ? 'It does not exist, or it is not shared with you.' : message(error)}
    action={gone ? undefined : <Button variant="secondary" onClick={retry}>Try again</Button>} />;
}
export function Section({ title, actions, children }: { title: string; actions?: ReactNode; children: ReactNode }) {
  return <section className={styles.section}><header><h2>{title}</h2>{actions}</header>{children}</section>;
}
export function Facts({ items }: { items: ([string, ReactNode] | null | false | undefined | '')[] }) {
  return <dl className={styles.facts}>{items.map(item => item && <div key={item[0]}><dt>{item[0]}</dt><dd>{item[1]}</dd></div>)}</dl>;
}
/** A coloured dot with its word beside it, so the colour is never alone. */
export function Status({ tone, children }: { tone: 'live' | 'ready' | 'wait' | 'bad' | 'off'; children: ReactNode }) {
  return <span className={styles.status} data-tone={tone}>{children}</span>;
}

/** Runs one change at a time. `error` is for the form it belongs to. */
export function useAction<A extends unknown[]>(task: (...input: A) => Promise<unknown>) {
  const [pending, setPending] = useState(false), [error, setError] = useState<unknown>(null);
  const latest = useRef(task), running = useRef(false);
  useEffect(() => { latest.current = task; });
  const run = useCallback(async (...input: A) => {
    if (running.current) return;
    running.current = true; setPending(true); setError(null);
    try { await latest.current(...input); } catch (failure) { setError(failure); } finally { running.current = false; setPending(false); }
  }, []);
  return { run, pending, error, clear: useCallback(() => setError(null), []) };
}
/** Asks for a note before something ends for good. */
export function EndDialog({ open, onOpenChange, title, description, label, placeholder, button, task }: { open: boolean; onOpenChange: (open: boolean) => void; title: string; description: string; label: string; placeholder: string; button: string; task: (note: string) => Promise<unknown> }) {
  const action = useAction(async (note: string) => { await task(note); onOpenChange(false); });
  return <Dialog open={open} onOpenChange={next => { if (!action.pending) { action.clear(); onOpenChange(next); } }}>
    <DialogContent title={title} description={description}>
      <form className={styles.form} onSubmit={event => { event.preventDefault(); void action.run(String(new FormData(event.currentTarget).get('note')).trim()); }}>
        <Textarea name="note" label={label} placeholder={placeholder} required maxLength={4000} rows={3} autoFocus />
        <Failure error={action.error} />
        <div className={styles.buttons}><Button type="submit" variant="danger" loading={action.pending}>{button}</Button><Button type="button" variant="ghost" disabled={action.pending} onClick={() => onOpenChange(false)}>Cancel</Button></div>
      </form>
    </DialogContent>
  </Dialog>;
}
export function Failure({ error, children }: { error: unknown; children?: ReactNode }) {
  return error ? <p className={styles.failure} role="alert"><TriangleAlert size={16} aria-hidden="true" /><span>{children ?? message(error)}</span></p> : null;
}

const ticks = new Set<() => void>();
let timer: ReturnType<typeof setInterval> | undefined, second = 0;
/** The time, for countdowns. One clock for the whole page. */
export function useNow(): number {
  return useSyncExternalStore(listener => {
    ticks.add(listener);
    timer ??= setInterval(() => { second = Date.now(); for (const tick of ticks) tick(); }, 10_000);
    return () => { ticks.delete(listener); if (!ticks.size) { clearInterval(timer); timer = undefined; } };
  }, () => { if (Date.now() - second > 10_000) second = Date.now(); return second; }, () => 0);
}
/** Names for account UUIDs: you, and everyone your profiles are shared with. */
export function usePeople() {
  const { auth } = useWorkspaceState(), { data } = useApi(resources.profiles());
  const names = new Map<string, string>();
  for (const profile of data?.items ?? []) for (const grant of profile.access_grants ?? []) if (grant.id && !grant.pending) names.set(grant.selector.replace(/^@/, '').toLowerCase(), grant.id.replace(/^@/, ''));
  return (id: string): string => id === auth?.identity.id ? 'You' : names.get(id.toLowerCase()) ?? `Account ${id.slice(0, 8)}`;
}
