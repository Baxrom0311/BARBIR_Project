import { uz } from '../i18n/uz'

export interface LicenseInfo { state: 'trial' | 'active' | 'expired' | 'revoked' | 'unknown'; plan: string; expires_at: string | null; days_left: number | null }
export interface ShopInfo { shop_id: string; store_name: string; license: LicenseInfo; devices: { active: number; limit: number } }
export interface Me { account_id: string; phone: string; shops: ShopInfo[] }
export interface SessionRow { id: string; device_name: string; kind: 'pos' | 'phone' | 'unknown'; created_at: string; last_seen: string; ip_masked: string; via: string; current?: boolean }
export interface AuthResult { phone: string; shops: { shop_id: string; store_name: string }[] }
export interface CodeName { code: string; name: string }
export interface DeviceCodeInfo {
  user_code: string; device_name: string; device_kind: string; device_id_tail: string; ip: string
  requested_seconds_ago: number; expires_in: number
  shops: { shop_id: string; store_name: string }[]; business_types: CodeName[]; plans: CodeName[]
}
export interface DeviceApproval { code: string; shop_id?: string; store_name?: string; business_type: string; plan: string }

export class ApiError extends Error {
  constructor(public status: number, public code: string, public retryAfter: number | null = null) {
    super(code || `http_${status}`)
  }
  get network() { return this.status === 0 }
}

const BASE = '/api/v1/web'

export async function request<T>(method: 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE', path: string, body?: unknown): Promise<T> {
  const init: RequestInit = { method, credentials: 'same-origin' }
  if (method !== 'GET') {
    init.headers = { 'Content-Type': 'application/json' }
    init.body = JSON.stringify(body ?? {})
  }
  let res: Response
  try {
    res = await fetch(BASE + path, init)
  } catch {
    throw new ApiError(0, 'network')
  }
  let data: any = null
  try { data = await res.json() } catch { /* empty body */ }
  if (!res.ok) {
    const ra = parseInt(res.headers.get('Retry-After') ?? '', 10)
    throw new ApiError(res.status, typeof data?.error === 'string' ? data.error : '', Number.isFinite(ra) ? ra : null)
  }
  return data as T
}

export const api = {
  register: (b: { phone: string; password: string; store_name: string }) => request<AuthResult>('POST', '/auth/register', b),
  login: (b: { phone: string; password: string }) => request<AuthResult>('POST', '/auth/login', b),
  logout: () => request<unknown>('POST', '/auth/logout', {}),
  me: () => request<Me>('GET', '/me'),
  sessions: (shopId: string) => request<{ sessions: SessionRow[] }>('GET', `/shops/${encodeURIComponent(shopId)}/sessions`),
  revoke: (shopId: string, sid: string) => request<{ ok: boolean }>('DELETE', `/shops/${encodeURIComponent(shopId)}/sessions/${encodeURIComponent(sid)}`),
  addShop: (store_name: string) => request<{ shop_id: string; store_name: string }>('POST', '/shops', { store_name }),
  deviceCode: (code: string) => request<DeviceCodeInfo>('GET', `/device-codes?code=${encodeURIComponent(code)}`),
  approveDevice: (b: DeviceApproval) => request<{ ok: boolean; shop_id: string; store_name: string }>('POST', '/device-codes/approve', b),
  denyDevice: (code: string) => request<{ ok: boolean }>('POST', '/device-codes/deny', { code }),
}

/** Normalizes a typed / scanned onboarding code: 6 symbols of the kassa alphabet (no 0/O/1/I), or '' when invalid. */
export function normalizeDeviceCode(raw: unknown): string {
  if (typeof raw !== 'string') return ''
  const s = raw.toUpperCase().replace(/[\s-]/g, '')
  return /^[A-HJ-NP-Z2-9]{6}$/.test(s) ? s : ''
}

export type AuthField = 'phone' | 'password' | 'store' | null

/** Maps a failed auth call to a user message and the field to focus. */
export function mapAuthError(e: unknown): { message: string; field: AuthField } {
  const m = uz.auth.err
  if (!(e instanceof ApiError)) return { message: m.unknown, field: null }
  if (e.network) return { message: m.network, field: null }
  if (e.status === 429 || e.code === 'too_many_attempts') {
    return { message: e.retryAfter ? `${m.too_many} ${m.retryIn(e.retryAfter)}` : `${m.too_many} Birozdan keyin qayta urining.`, field: null }
  }
  if (e.status === 503 || e.code === 'busy') return { message: e.retryAfter ? `${m.busy} (${m.retryIn(e.retryAfter)})` : m.busy, field: null }
  switch (e.code) {
    case 'phone_taken': return { message: m.phone_taken, field: 'phone' }
    case 'invalid_phone': return { message: m.invalid_phone, field: 'phone' }
    case 'invalid_password': return { message: m.invalid_password, field: 'password' }
    case 'invalid_store_name': return { message: m.invalid_store_name, field: 'store' }
    case 'invalid_credentials': return { message: m.invalid_credentials, field: 'password' }
    default: return { message: m.unknown, field: null }
  }
}
