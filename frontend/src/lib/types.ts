export interface Identity { id: string; name: string; kind: 'carbon' | 'silicon' }
export interface AuthSession { access_token: string; refresh_token: string; expires_at: string; identity: Identity; services?: string[] }
export interface Location { code: string; name: string }
export interface ProfileAccessGrant { selector: string; id?: string | null; pending: boolean }
export interface Profile { id: string; name: string; fingerprint: string; location: Location; access: string[]; access_grants?: ProfileAccessGrant[]; owner_id: string; sessions_run: number; status: string; created_at?: string; ended_at?: string | null; end_note?: string | null }
export interface Usage { session_id?: string; started_at?: string; sessions?: number; browser_seconds: number; proxy_bytes_in: number; proxy_bytes_out: number; proxy_bytes_unclassified?: number; cost?: { total?: { micros: number; currency: string } } }
export interface UsageLimits { concurrent_browser_limit: number; rate_limit?: number | null; checked_at: string }
export interface Session { id: string; profile_id?: string | null; incognito?: boolean; name: string; description: string; status: string; initiator_id: string; participant_ids?: string[]; ttl?: string; language?: string | null; location?: Location | null; started_at: string; expires_at: string; ended_at?: string | null; end_note?: string | null; usage: Usage }
export interface Recording { session_id: string; owner_id: string; session_name: string; session_description: string; status: string; created_at: string; duration_seconds: number; size_bytes: number; briefcase_link?: string; delivery_error?: string; storage?: 'ready' | 'archived' | 'requested'; ready_until?: string; requested_at?: string; purge_at?: string }
export interface PendingLive { id: string; grant: string }
/** One page of a list, newest first. `next_cursor` is there while the server has more. */
export interface List<T> { items: T[]; next_cursor?: string | null }
