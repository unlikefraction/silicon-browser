import { date } from './format';
import type { Recording } from './types';

const PROBLEMS: Record<string, string> = {
  recording_source_unavailable: 'The browser service has not made a recording available. Refresh to check its status.',
  native_recording_unavailable: 'The browser service did not provide a recording for this session.',
  recording_expired: 'This recording was not saved in time, and is gone.',
  recording_not_stored: 'This recording could not be saved.',
};
const deleted = (item: Recording) => item.purge_at ? ` It is deleted on ${date(item.purge_at)}.` : '';
/** Why a recording can't be watched now, and what happens next. Empty when it can. */
export function recordingStatusMessage(item: Recording): string {
  if (item.status === 'trashed') return '';
  if (item.status === 'available') {
    if (item.storage === 'archived') return `In the archive. Getting it back takes up to 2 days.${deleted(item)}`;
    if (item.storage === 'requested') return `Coming back from the archive.${item.requested_at ? ` You can watch it by ${date(new Date(Date.parse(item.requested_at) + 48 * 36e5).toISOString())}.` : ''}`;
    return '';
  }
  if (item.delivery_error) return PROBLEMS[item.delivery_error] || 'This recording is currently unavailable.';
  return item.status === 'pending' ? 'This recording is not available yet. Refresh to check its status.' : '';
}
/** Saved recordings are AV1 videos, which Safari plays only on newer Apple devices. */
export function playsHere(item: Recording): boolean {
  return !item.storage || typeof document === 'undefined' || document.createElement('video').canPlayType('video/mp4; codecs="av01.0.08M.08"') !== '';
}
