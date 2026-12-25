import type { Usage } from './types';

/** Dates read the same for everyone, like the rest of the interface: 25 Dec 2026, 14:05. The clock is the viewer's. */
const LOCALE = 'en-GB';
const thisYear = (value: Date) => value.getFullYear() === new Date().getFullYear();
export const date = (value: string) => {
  const at = new Date(value);
  return at.toLocaleString(LOCALE, { day: 'numeric', month: 'short', ...(thisYear(at) ? {} : { year: 'numeric' }), hour: '2-digit', minute: '2-digit' });
};
export const day = (value: Date, options: Intl.DateTimeFormatOptions = {}) => value.toLocaleDateString(LOCALE, { day: 'numeric', month: 'short', timeZone: 'UTC', ...options });
export const clock = (value: string) => new Date(value).toLocaleTimeString(LOCALE, { hour: '2-digit', minute: '2-digit' });
/** `45 s`, `12 min`, `1 h 20 min`. */
export const duration = (seconds: number) => {
  if (seconds < 60) return `${Math.max(0, Math.round(seconds))} s`;
  const total = Math.round(seconds / 60), hours = Math.floor(total / 60);
  return hours ? `${hours} h${total % 60 ? ` ${total % 60} min` : ''}` : `${total} min`;
};
/** Time left until `value`, or an empty text once it has passed. */
export const left = (value: string, now = Date.now()) => {
  const seconds = (Date.parse(value) - now) / 1000;
  return seconds > 0 ? `${seconds < 60 ? 'under 1 min' : duration(Math.ceil(seconds / 60) * 60)} left` : '';
};
export const money = (micros: number, currency: string) => new Intl.NumberFormat('en-US', { style: 'currency', currency, minimumFractionDigits: 2, maximumFractionDigits: micros && micros < 10_000 ? 4 : 2 }).format(micros / 1e6);
export const cost = (value?: Usage) => value?.cost?.total?.currency ? money(value.cost.total.micros, value.cost.total.currency) : 'Pending';
export const bytes = (value: number) => value >= 1e9 ? `${(value / 1e9).toFixed(2)} GB` : `${(value / 1e6).toFixed(1)} MB`;
export const splitAccess = (value: string) => value.split(',').map(item => item.trim()).filter(Boolean);
export const traffic = (value: Usage) => value.proxy_bytes_in + value.proxy_bytes_out + (value.proxy_bytes_unclassified ?? 0);
/** Browser minutes for each UTC day, empty days included. A session counts on the day it started. */
export function perDay(rows: Usage[], days: number, now = Date.now()) {
  const minutes = new Map<string, number>();
  for (const row of rows) if (row.started_at) { const key = new Date(row.started_at).toISOString().slice(0, 10); minutes.set(key, (minutes.get(key) ?? 0) + row.browser_seconds / 60); }
  const every = days <= 7 ? 1 : days <= 30 ? 7 : 14;
  return Array.from({ length: days }, (_, index) => {
    const at = new Date(now - (days - 1 - index) * 864e5), key = at.toISOString().slice(0, 10);
    return { key, label: day(at, { weekday: 'short' }), ...((days - 1 - index) % every === 0 ? { axisLabel: day(at) } : {}), value: minutes.get(key) ?? 0 };
  });
}
