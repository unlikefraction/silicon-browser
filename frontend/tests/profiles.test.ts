import assert from 'node:assert/strict';
import { test } from 'node:test';
import { profileAccess } from '../src/lib/profiles';
import type { Profile } from '../src/lib/types';

test('profile access keeps canonical selectors with optional display metadata', () => {
  const owner = '@11111111-1111-4111-8111-111111111111';
  const profile: Profile = { id: 'profile', name: 'Research', fingerprint: 'fp', location: { code: 'us', name: 'United States' }, owner_id: owner.slice(1), access: [owner, '@si:future-agent'], sessions_run: 0, status: 'active' };
  assert.deepEqual(profileAccess(profile), [{ selector: owner, pending: false }, { selector: '@si:future-agent', pending: true }]);
  profile.access_grants = [{ selector: owner, id: 'c:renamed-owner', pending: false }, { selector: '@si:future-agent', id: 'si:future-agent', pending: true }];
  assert.deepEqual(profileAccess(profile), profile.access_grants);
  assert.deepEqual(profileAccess(profile).map(grant => grant.selector), profile.access);
});
