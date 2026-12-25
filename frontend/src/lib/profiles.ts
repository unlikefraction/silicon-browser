import type { Profile, ProfileAccessGrant } from './types';

/** Keep the stored selector when displaying a friendly ID: handles can change or belong to another account later. */
export function profileAccess(profile: Profile): ProfileAccessGrant[] {
  return profile.access.map(selector => profile.access_grants?.find(grant => grant.selector === selector)
    ?? { selector, pending: /^@(?:c|si):/.test(selector) });
}
