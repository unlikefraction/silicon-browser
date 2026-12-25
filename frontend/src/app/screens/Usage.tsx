import { useMemo, useState, type ReactNode } from 'react';
import { Gauge } from 'lucide-react';
import { BarChart } from '@teamofsilicons/silicon-ui/bar-chart';
import { EmptyState } from '@teamofsilicons/silicon-ui/empty-state';
import SegmentedControl from '@teamofsilicons/silicon-ui/segmented-control';
import { bytes, cost, date, duration, money, perDay, traffic } from '@/lib/format';
import type { Usage as UsageRow } from '@/lib/types';
import { Problem, Screen, Section, styles, Waiting } from '../parts';
import * as resources from '../resources';
import { paths } from '../router';
import { useApi } from '../workspace';

const ranges = [{ value: '7', label: '7 days' }, { value: '30', label: '30 days' }, { value: '90', label: '90 days' }];
let lastRange = '30';
const SHOWN = 20;

export function Usage() {
  const [range, setRange] = useState(lastRange), days = Number(range);
  const { data, error, refresh } = useApi(resources.usage(resources.lastDays(days)), 60_000), { data: limits } = useApi(resources.limits());
  const { data: sessions } = useApi(resources.sessions());
  const names = useMemo(() => new Map(sessions?.items.map(item => [item.id, item.name])), [sessions]);
  const rows = data?.items;
  const bars = useMemo(() => perDay(rows ?? [], days), [rows, days]);
  const [all, setAll] = useState(false);
  return <Screen title="Usage" actions={<SegmentedControl size="xs" label="Period" options={ranges} value={range} onValueChange={value => { lastRange = value; setRange(value); }} />}>
    {!rows ? error ? <Problem error={error} retry={() => void refresh()} what="your usage" /> : <Waiting label="Loading usage" />
      : <>
        <dl className={styles.totals}>
          <Total label="Browser time">{duration(sum(rows, row => row.browser_seconds))}</Total>
          <Total label="Cost">{totalCost(rows)}</Total>
          <Total label="Network traffic">{bytes(sum(rows, traffic))}</Total>
          <Total label="Sessions">{rows.length}</Total>
        </dl>
        {!rows.length ? <EmptyState icon={<Gauge size={20} />} title={`Nothing in the last ${days} days`} description="Browser time, traffic and cost show up here once a session has run." /> : <>
          <div className={styles.chart}><BarChart data={bars} label="Browser minutes a day" period={`Last ${days} days, UTC`} unit="min" averageLabel="Average a day" valueLabel="Browser time" categoryLabel="Day" height={180} formatValue={value => value.toLocaleString('en-US', { maximumFractionDigits: 1 })} /></div>
          <Section title="By session">
            <ul className={styles.list} aria-label="Usage by session">{(all ? rows : rows.slice(0, SHOWN)).map(row => <li key={row.session_id}><a className={styles.row} href={paths.session(row.session_id!)}>
              <span className={styles.what}><strong>{names.get(row.session_id!) ?? `Session ${row.session_id!.slice(0, 8)}`}</strong><span>{row.started_at ? date(row.started_at) : ''}</span></span>
              <span className={styles.who}>{bytes(traffic(row))}</span>
              <span className={styles.when}><span>{duration(row.browser_seconds)}</span><span>{cost(row)}</span></span>
            </a></li>)}</ul>
            {rows.length > SHOWN && !all && <div className={styles.more}><button type="button" className={styles.link} onClick={() => setAll(true)}>Show all {rows.length}</button></div>}
          </Section>
        </>}
        {limits && <p className={styles.hint}>Up to {limits.concurrent_browser_limit} browsers can run at once. Everyone on Silicon Browser shares this limit.</p>}
      </>}
  </Screen>;
}
const sum = (rows: UsageRow[], of: (row: UsageRow) => number) => rows.reduce((total, row) => total + of(row), 0);
/** Costs in one currency add up. More than one is shown side by side, never mixed. */
function totalCost(rows: UsageRow[]) {
  const totals = new Map<string, number>();
  for (const { cost: value } of rows) if (value?.total?.currency) totals.set(value.total.currency, (totals.get(value.total.currency) ?? 0) + value.total.micros);
  return totals.size ? [...totals].map(([currency, micros]) => money(micros, currency)).join(' + ') : '—';
}
function Total({ label, children }: { label: string; children: ReactNode }) { return <div><dt>{label}</dt><dd>{children}</dd></div>; }
