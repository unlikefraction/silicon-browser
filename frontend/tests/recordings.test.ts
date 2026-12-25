import test from 'node:test';
import assert from 'node:assert/strict';
import { playsHere, recordingStatusMessage } from '../src/lib/recordings';
import type { Recording } from '../src/lib/types';

const pending: Recording = { session_id: 'session-1', owner_id: 'owner', session_name: 'Example', session_description: 'Example recording', status: 'pending', created_at: '2026-09-06T00:00:00Z', duration_seconds: 114, size_bytes: 0, delivery_error: 'recording_authorization_required' };

test('retired delivery failures do not suggest removed authorization or retry flows', () => {
  const message = recordingStatusMessage(pending);
  assert.equal(message, 'This recording is currently unavailable.');
});

test('provider source availability can be checked without promising automatic delivery', () => {
  const message = recordingStatusMessage({ ...pending, delivery_error: 'recording_source_unavailable' });
  assert.match(message, /Refresh to check its status/);
  assert.doesNotMatch(message, /delivery|automatically/);
});

test('available provider replays do not display stale legacy delivery errors', () => {
  assert.equal(recordingStatusMessage({ ...pending, status: 'available' }), '');
});

test('missing provider recordings retain the specific status detail', () => {
  assert.match(recordingStatusMessage({ ...pending, status: 'failed', delivery_error: 'native_recording_unavailable' }), /did not provide a recording/);
});

test('an archived recording says how long it takes, and when it is deleted', () => {
  const stored: Recording = { ...pending, status: 'available', delivery_error: undefined, storage: 'archived', purge_at: '2027-03-05T12:00:00Z' };
  assert.match(recordingStatusMessage(stored), /^In the archive\. Getting it back takes up to 2 days\. It is deleted on 5 Mar 2027/);
  assert.match(recordingStatusMessage({ ...stored, storage: 'requested', requested_at: '2026-09-10T08:00:00Z' }), /^Coming back from the archive\. You can watch it by 12 Sept?/);
  assert.equal(recordingStatusMessage({ ...stored, storage: 'ready' }), '');
  assert.match(recordingStatusMessage({ ...pending, status: 'failed', delivery_error: 'recording_expired' }), /is gone/);
  assert.equal(playsHere({ ...stored, storage: undefined }), true, 'older recordings are ordinary videos');
});
