import type { AuthSession, List } from './types';

export class ApiError extends Error {
  /** The API's fixed error code (docs/API.md), or `network` when no answer arrived. Decide by this, never by the message. */
  code?: string;
  details: Record<string, unknown> = {};
  retryAfterMs?: number;
  constructor(message: string, public authRejected = false, public status?: number) { super(message); }
}
interface Envelope<T> { data: T; next_cursor?: string | null }
/** Starting or ending a browser waits for the provider; reading never takes this long. */
const READ_TIMEOUT = 20_000, CHANGE_TIMEOUT = 180_000;
const pause = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
export function publicError(value: unknown): string {
  const message = value instanceof Error ? value.message : 'Something went wrong. Please try again.';
  return message.replace(/browser[ -]?use|tiny[ -]?fish/gi, 'browser service');
}
export function acceptAuth(value: AuthSession, identity?: string, kind?: AuthSession['identity']['kind']): AuthSession {
  if (!/^[-A-Za-z0-9_]+\.[-A-Za-z0-9_]+\.[-A-Za-z0-9_]+$/.test(value?.access_token || '') || value.access_token.length > 16384 ||
      !/^sar_[A-Za-z0-9_-]{1,16380}$/.test(value?.refresh_token || '') ||
      !validIdentity(value.identity) || (identity && value.identity.id !== identity) || (kind && value.identity.kind !== kind) ||
      !Number.isFinite(Date.parse(value.expires_at))) throw new Error('Sign-in did not match your Browser account. Please sign in again.');
  const { access_token, refresh_token, expires_at, identity: account, services } = value;
  return { access_token, refresh_token, expires_at, identity: account, ...(services === undefined ? {} : { services }) };
}
function validIdentity(value: AuthSession['identity']): boolean {
  return typeof value?.name === 'string' && typeof value.id === 'string' &&
    /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(value.id) &&
    ['carbon', 'silicon'].includes(value.kind);
}
export class BrowserApi {
  private session: AuthSession | null = null;
  private generation = 0;
  private refreshing: Promise<void> | null = null;
  private closed = false;
  constructor(readonly origin: string, private fetcher: typeof fetch = fetch.bind(globalThis), private persist?: (session: AuthSession | null, previous: AuthSession | null) => void, private renew?: (session: AuthSession, exchange: (latest: AuthSession) => Promise<AuthSession>) => Promise<AuthSession>) {}
  close() { this.closed = true; this.session = null; this.generation++; this.refreshing = null; }
  setSession(session: AuthSession | null, persist = true) {
    if (persist) this.persist?.(session, this.session);
    this.session = session; this.generation++;
    this.refreshing = null;
  }
  currentSession() { return this.session; }
  async request<T>(path: string, method = 'GET', body?: unknown, session = this.session, idempotencyKey?: string): Promise<T> {
    return (await this.send<T>(path, method, body, session, idempotencyKey)).data;
  }
  private async send<T>(path: string, method: string, body: unknown, session: AuthSession | null, idempotencyKey?: string): Promise<Envelope<T>> {
    if (this.closed) throw new ApiError('This workspace has been closed.');
    const endpoint = `${this.origin}/api/v1${path}`;
    const headers: Record<string, string> = { Accept: 'application/json' };
    if (session) headers.Authorization = `Bearer ${session.access_token}`;
    if (idempotencyKey) headers['Idempotency-Key'] = idempotencyKey;
    if (body !== undefined) headers['Content-Type'] = 'application/json';
    let response: Response;
    try { response = await this.fetcher(endpoint, { method, headers, body: body === undefined ? undefined : JSON.stringify(body), credentials: 'omit', cache: 'no-store', redirect: 'error', signal: AbortSignal.timeout(method === 'GET' ? READ_TIMEOUT : CHANGE_TIMEOUT) }); }
    catch { throw Object.assign(new ApiError(method === 'GET' ? 'Browser could not be reached. Check your connection and try again.' : 'Connection interrupted. A submitted change may have completed. Refresh its status before trying again.'), { code: 'network' }); }
    let envelope;
    try { envelope = await response.json(); } catch { throw new ApiError(`The server returned an unreadable response (${response.status}). Refresh status before repeating a change.`); }
    if (this.closed) throw new ApiError('This workspace has been closed.');
    if (!response.ok) {
      const error = envelope.error || {};
      const fields = Array.isArray(error.fields) ? error.fields.map((field: {field: string; message: string}) => `${field.field}: ${field.message}`).join(' · ') : '';
      const failure = new ApiError(publicError(new Error(`${error.message || 'Request failed'}${fields ? ` — ${fields}` : ''}${error.request_id ? ` (Request ${error.request_id})` : ''}`)), response.status === 401 && response.headers.get('x-sb-auth-rejected') === '1', response.status);
      const wait = Number(error.retry_after_ms ?? Number(response.headers.get('retry-after')) * 1000);
      throw Object.assign(failure, { code: error.code, details: error.details ?? {}, ...(wait > 0 ? { retryAfterMs: wait } : {}) });
    }
    return envelope as Envelope<T>;
  }
  private async refresh(session: AuthSession, generation: number) {
    if (!this.session || generation !== this.generation) throw new ApiError('Sign-in changed. Please try again.');
    if (session !== this.session) return;
    if (!this.refreshing) {
      const exchange = async (latest: AuthSession) => {
        if (this.session !== session || generation !== this.generation) throw new ApiError('Sign-in changed during renewal.');
        const result = await this.request<AuthSession>('/auth/refresh', 'POST', { refresh_token: latest.refresh_token, contract_version: 2 }, null);
        if (!this.renew && (this.session !== session || generation !== this.generation)) throw new ApiError('Sign-in changed during renewal.');
        return acceptAuth(result, session.identity.id, session.identity.kind);
      };
      // Shared browser storage coordinates rotation across every open tab.
      if (!this.renew) this.persist?.(null, session);
      const operation = (this.renew ? this.renew(session, exchange) : exchange(session))
        .then(result => {
          if (this.session !== session || generation !== this.generation) throw new ApiError('Sign-in changed during renewal.');
          const renewed = acceptAuth(result, session.identity.id, session.identity.kind);
          if (!this.renew) this.persist?.(renewed, session);
          this.session = renewed;
        }).catch(error => {
          if (this.session === session && generation === this.generation) {
            if (this.renew) this.setSession(null, false);
            else this.setSession(null);
            throw new ApiError('Your sign-in could not be renewed. Sign in again.');
          }
          throw error;
        });
      this.refreshing = operation;
      // A lost Accounts refresh response must not resend a possibly spent token.
      void operation.then(() => { if (this.refreshing === operation) this.refreshing = null; }, () => {});
    }
    await this.refreshing;
  }
  /** Signs a request with a fresh token. Only a verified rejection before the API acted permits one replay. */
  private async signed<T>(path: string, method: string, body?: unknown, idempotencyKey?: string): Promise<Envelope<T>> {
    const session = this.session, generation = this.generation;
    if (!session) throw new ApiError('Sign in to continue.');
    const settled = <V>(result: V): V => { if (generation !== this.generation) throw new ApiError('Sign-in changed. Please try again.'); return result; };
    if (Date.parse(session.expires_at) <= Date.now() + 60000) await this.refresh(session, generation);
    const sent = settled(this.session);
    if (!sent) throw new ApiError('Sign-in changed. Please try again.');
    try { return settled(await this.send<T>(path, method, body, sent, idempotencyKey)); }
    catch (error) {
      if (!(error instanceof ApiError) || !error.authRejected) throw error;
      await this.refresh(sent, generation);
      const renewed = settled(this.session);
      if (!renewed) throw new ApiError('Sign-in changed. Please try again.');
      return settled(await this.send<T>(path, method, body, renewed, idempotencyKey));
    }
  }
  /** One request, sent once: for changes, and wherever a repeat must be the person's decision. */
  async call<T>(path: string, method = 'GET', body?: unknown, idempotencyKey?: string): Promise<T> {
    return (await this.signed<T>(path, method, body, idempotencyKey)).data;
  }
  /** Reading is safe to repeat, so a lost connection or a busy server gets one more try before anyone is told. */
  private async reread<T>(path: string): Promise<Envelope<T>> {
    try { return await this.signed<T>(path, 'GET'); }
    catch (error) {
      if (!(error instanceof ApiError) || !(error.code === 'network' || error.status === 429 || error.status === 502 || error.status === 503)) throw error;
      await pause(Math.min(error.retryAfterMs ?? 800, 5000));
      return this.signed<T>(path, 'GET');
    }
  }
  async read<T>(path: string): Promise<T> { return (await this.reread<T>(path)).data; }
  /** One page of a list, or all of it without `limit`. */
  async list<T>(path: string, { filter, limit, cursor }: { filter?: string; limit?: number; cursor?: string } = {}): Promise<List<T>> {
    const query = new URLSearchParams({ ...(filter ? { filter } : {}), ...(limit ? { limit: String(limit) } : {}), ...(cursor ? { cursor } : {}) }).toString();
    const { data, next_cursor } = await this.reread<T[]>(`${path}${query ? `?${query}` : ''}`);
    return { items: data, next_cursor };
  }
}
export function safeHttps(value?: string, disallowedOrigin?: string): string | null {
  if (!value) return null;
  try { const url = new URL(value); return url.protocol === 'https:' && !url.username && !url.password && url.origin !== disallowedOrigin ? url.href : null; } catch { return null; }
}
export const segment = encodeURIComponent;
