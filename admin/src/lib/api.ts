// Admin API client: same-origin requests with the httpOnly bz_admin session cookie (never readable from JS).
// State-changing requests always send a JSON body (the server's CSRF rule).

import type { Cycle, Invoice, PayLinks, Subscription } from './billing'

export type Role = 'owner' | 'support' | 'readonly'
export type TenantStatus = 'lead' | 'trial' | 'active' | 'past_due' | 'suspended' | 'churned'

export interface AdminMe {
  id: string; email: string; name: string; role: Role
  totp_enabled: boolean; totp_required: boolean; last_login_at: string | null
}
export interface AdminUser {
  id: string; email: string; name: string; role: Role; totp_enabled: boolean; disabled: boolean
  created_at: string; last_login_at: string | null
}
export interface Plan { code: string; name: string; price_uzs: number; period_days: number }
export interface Tenant {
  shop_id: string; registered: boolean; name: string; status: TenantStatus; plan_code: string; business_type: string
  notes: string; owner_phone: string; created_at: string | null; devices: number; last_seen: string | null
  open_alerts: number; open_critical: number; sales_7d: number; revenue_7d_uzs: number; updated_at: string | null
}
export interface TenantsAnswer { generated_at: string; tenants: Tenant[]; plans: Plan[]; statuses: TenantStatus[] }
export interface Heartbeat {
  last_seen?: string; version: string; pending: number; failed: number; last_backup_at: string; quick_check_ok: boolean | null
  kassa_no: number; app_version?: string; os_version?: string; clock_skew_sec?: number; last_sync_ok_at?: string
  last_error?: string; db_size_bytes?: number; free_disk_bytes?: number; integrity_check?: string
  printer_status?: string; printer_transport?: string; scanner_connected?: boolean; license_state?: string
  license_days_left?: number; crash_count_24h?: number; outbox_pending?: number; outbox_failed?: number
}
export interface Device {
  device_id: string; kassa_no: number; app_version: string; first_seen: string; last_seen: string; heartbeat?: Heartbeat
}
export interface MirrorLicense {
  id: string; kind: 'license' | 'trial'; plan_code: string; status: string; starts_at: string | null; expires_at: string | null
  device_limit: number; devices: number; key_last4: string; notes: string; created_at: string
}
export interface RegistryLicense {
  key: string; key_last4: string; customer: string; status: string; max_devices: number; activations: number
  valid_until: string | null; created_at: string | null
}
export interface RegistryTrial { id: string; started_at: string | null; ends_at: string | null; devices: number; blocked: boolean }
export interface LicenseInfo { state: string; plan: string; ends_at: string | null; days_left: number | null }
export interface ModuleDef { code: string; kind: 'general' | 'cafe' | 'soon'; cafe_alias?: string[] }
export interface ModulesView {
  business_type: string; configured: boolean; modules: Record<string, boolean>; effective: string[]; updated_at: string
  registry: ModuleDef[]; defaults: Record<string, string[]>
}
export interface Alert {
  id: number; rule: string; severity: 'info' | 'warn' | 'critical'; shop_id: string; shop_name?: string; device_id?: string
  fingerprint: string; first_seen: string; last_seen: string; resolved_at: string | null; details: Record<string, unknown>
  acked_by?: string; acked_at: string | null; last_notified_at: string | null; notifications: number
}
export interface AuditEntry { id: number; at: string; actor: string; action: string; tenant_id: string; details: Record<string, unknown> }
export interface SyncRejection { device_id: string; rejected: number; created_at: string }
export interface TenantCard {
  tenant: Tenant; devices: Device[]; licenses: MirrorLicense[]; registry_licenses: RegistryLicense[]
  registry_trials: RegistryTrial[]; license_info: LicenseInfo | null; modules?: ModulesView; alerts?: Alert[]
  sync_rejections: SyncRejection[]; audit: AuditEntry[]; plans: Plan[]; statuses: TenantStatus[]
}
export interface DeviceCommand { id: string; device_id?: string; kind: string; created_at?: string; delivered_at?: string; done_at?: string; result?: unknown }
export interface FleetDevice {
  device_id: string; kassa_no: number; kind: 'kassa' | 'other'; version: string; first_seen: string | null; last_seen: string | null
  heartbeat_at: string | null; pending: number; failed: number; last_backup_at: string; quick_check_ok: boolean | null; revoked: boolean
}
export interface FleetShop {
  shop_id: string; name: string; last_seen: string | null; devices: FleetDevice[]; versions: string[]
  open_alerts: { critical: number; warn: number; info: number }; license?: { state: string; plan: string; ends_at: string | null; days_left: number | null }
}
export interface Fleet { generated_at: string; shops: FleetShop[]; server_open_alerts: Record<string, number> }
export interface TotpSetup { secret: string; otpauth_url: string; qr_png_base64?: string }

export class ApiError extends Error {
  constructor(public status: number, public code: string, public retryAfter: number | null = null) {
    super(code || `http_${status}`)
  }
  get network() { return this.status === 0 }
}

const BASE = '/api/v1/admin'

type Method = 'GET' | 'POST' | 'PUT' | 'PATCH'

/** Called on 401 not_logged_in from any non-auth request (the session ended): the app goes to the login page. */
let onLoggedOut: (() => void) | null = null
export function setLoggedOutHandler(fn: (() => void) | null) { onLoggedOut = fn }

export async function request<T>(method: Method, path: string, body?: unknown): Promise<T> {
  const init: RequestInit = { method, credentials: 'same-origin', headers: { Accept: 'application/json' } }
  if (method !== 'GET') {
    init.headers = { Accept: 'application/json', 'Content-Type': 'application/json' }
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
    const code = typeof data?.error === 'string' ? data.error : ''
    if (res.status === 401 && code === 'not_logged_in' && !path.startsWith('/auth/') && onLoggedOut) onLoggedOut()
    throw new ApiError(res.status, code, Number.isFinite(ra) ? ra : null)
  }
  return data as T
}

const enc = encodeURIComponent

function query(q: Record<string, string | number | undefined>): string {
  const p = new URLSearchParams()
  for (const [k, v] of Object.entries(q)) if (v !== undefined && v !== '') p.set(k, String(v))
  const s = p.toString()
  return s ? `?${s}` : ''
}

export const api = {
  login: (b: { email: string; password: string; totp_code?: string }) => request<{ admin: AdminMe }>('POST', '/auth/login', b),
  logout: () => request<{ ok: boolean }>('POST', '/auth/logout', {}),
  me: () => request<AdminMe>('GET', '/auth/me'),
  totpSetup: () => request<TotpSetup>('POST', '/auth/totp/setup', {}),
  totpVerify: (code: string) => request<{ ok: boolean; admin: AdminMe }>('POST', '/auth/totp/verify', { code }),

  tenants: (q: { status?: string; plan?: string; q?: string } = {}) => {
    const p = new URLSearchParams()
    for (const [k, v] of Object.entries(q)) if (v) p.set(k, v)
    const qs = p.toString()
    return request<TenantsAnswer>('GET', '/tenants' + (qs ? `?${qs}` : ''))
  },
  tenant: (shop: string) => request<TenantCard>('GET', `/tenants/${enc(shop)}`),
  patchTenant: (shop: string, b: { status?: string; plan_code?: string; notes?: string }) =>
    request<{ tenant: Tenant }>('PATCH', `/tenants/${enc(shop)}`, b),
  putModules: (shop: string, b: { business_type: string; modules: Record<string, boolean> }) =>
    request<ModulesView>('PUT', `/shops/${enc(shop)}/modules`, b),
  requestDiagnostics: (shop: string, device: string) =>
    request<{ command: DeviceCommand; created: boolean }>('POST', `/shops/${enc(shop)}/devices/${enc(device)}/diagnostics`, {}),
  diagnostics: (shop: string, device: string) =>
    request<{ commands: DeviceCommand[] }>('GET', `/shops/${enc(shop)}/devices/${enc(device)}/diagnostics?limit=5`),
  extendLicense: (key: string, days: number) => request<unknown>('POST', `/licenses/${enc(key)}/extend`, { days }),
  revokeLicense: (key: string) => request<unknown>('POST', `/licenses/${enc(key)}/revoke`, {}),
  releaseLicense: (key: string) => request<unknown>('POST', `/licenses/${enc(key)}/release`, {}),

  alerts: (status: 'open' | 'resolved' | 'all' = 'open', shop = '') =>
    request<{ status: string; alerts: Alert[] }>('GET', `/alerts?status=${status}${shop ? `&shop_id=${enc(shop)}` : ''}&limit=500`),
  ackAlert: (id: number) => request<Alert>('POST', `/alerts/${id}/ack`, {}),
  fleet: () => request<Fleet>('GET', '/fleet'),
  audit: (q: { tenant?: string; actor?: string; action?: string; before_id?: number } = {}) => {
    const p = new URLSearchParams({ limit: '100' })
    for (const [k, v] of Object.entries(q)) if (v) p.set(k, String(v))
    return request<{ entries: AuditEntry[] }>('GET', `/audit?${p.toString()}`)
  },
  subscriptions: (q: { status?: string; shop?: string; limit?: number } = {}) =>
    request<{ subscriptions: Subscription[] }>('GET', '/billing/subscriptions' + query(q)),
  invoices: (q: { status?: string; shop?: string; limit?: number } = {}) =>
    request<{ invoices: Invoice[] }>('GET', '/billing/invoices' + query(q)),
  markPaid: (invoiceId: string, b: { method: 'cash' | 'bank'; reference: string }) =>
    request<{ invoice: Invoice; subscription: Subscription }>('POST', `/billing/invoices/${enc(invoiceId)}/mark-paid`, b),
  createInvoice: (shop: string, b: { plan_code: string; billing_cycle: Cycle }) =>
    request<{ invoice: Invoice; pay_links: PayLinks }>('POST', `/billing/shops/${enc(shop)}/invoices`, b),
  extendTrial: (shop: string, days: number) => request<{ subscription: Subscription }>('POST', `/billing/shops/${enc(shop)}/trial`, { days }),
  changePlan: (shop: string, plan_code: string) => request<{ subscription: Subscription }>('POST', `/billing/shops/${enc(shop)}/plan`, { plan_code }),

  admins: () => request<{ admins: AdminUser[] }>('GET', '/users'),
  createAdmin: (b: { email: string; name: string; role: Role; password: string }) => request<AdminUser>('POST', '/users', b),
  updateAdmin: (id: string, b: { name?: string; role?: Role; disabled?: boolean; password?: string; reset_totp?: boolean }) =>
    request<AdminUser>('PATCH', `/users/${enc(id)}`, b),
}

/** Uzbek message for an API error. */
export function errorText(e: unknown): string {
  if (!(e instanceof ApiError)) return "Kutilmagan xato. Qayta urinib ko'ring."
  if (e.network) return "Server bilan aloqa yo'q. Internetni tekshiring."
  const map: Record<string, string> = {
    invalid_credentials: "Email yoki parol noto'g'ri.",
    totp_required: 'Ilovadagi 6 xonali kodni kiriting.',
    invalid_totp: "Kod noto'g'ri yoki allaqachon ishlatilgan. Keyingi kodni kutib kiriting.",
    too_many_attempts: "Juda ko'p urinish." + (e.retryAfter ? ` ${Math.ceil(e.retryAfter / 60)} daqiqadan keyin qayta urining.` : ''),
    not_logged_in: 'Sessiya tugadi. Qayta kiring.',
    forbidden_role: "Bu amal uchun huquqingiz yetarli emas.",
    totp_setup_required: 'Avval ikki bosqichli himoyani (TOTP) yoqing.',
    bad_origin: "So'rov ruxsat etilmagan manzildan keldi.",
    admin_requires_postgresql: 'Server PostgreSQL bilan ishlamayapti.',
    license_admin_disabled: "Admin API o'chiq.",
    license_not_configured: 'Litsenziya tizimi sozlanmagan.',
    tenant_not_found: 'Mijoz topilmadi.',
    unknown_plan: "Bunday tarif yo'q.",
    invalid_status: "Holat noto'g'ri.",
    invalid_notes: 'Izoh juda uzun.',
    invalid_password: "Parol 12-128 belgi bo'lishi kerak.",
    invalid_email: "Email noto'g'ri.",
    invalid_role: "Rol noto'g'ri.",
    admin_email_taken: 'Bu email bilan admin allaqachon bor.',
    last_owner: "Oxirgi egani (owner) o'chirib yoki pasaytirib bo'lmaydi.",
    cannot_disable_self: "O'zingizni o'chira olmaysiz.",
    device_not_found: 'Qurilma topilmadi.',
    alert_not_found: 'Ogohlantirish topilmadi.',
    module_not_available: 'Bu modul hali tayyor emas.',
    totp_already_enabled: 'TOTP allaqachon yoqilgan.',
    busy: 'Server band. Birozdan keyin urining.',
    billing_requires_postgresql: 'Billing PostgreSQL bilan ishlaydi: bu serverda yoqilmagan.',
    invalid_method: "To'lov usuli naqd yoki bank bo'lishi kerak.",
    invalid_reference: 'Izoh 200 belgidan oshmasin.',
    invalid_days: "Kunlar soni 1 dan 366 gacha bo'lsin.",
    invalid_plan: "Bu tarifni tanlab bo'lmaydi (bepul tarifga hisob-faktura yozilmaydi).",
    invalid_cycle: "Davr oylik yoki yillik bo'lsin.",
    invalid_shop: "Do'kon ID noto'g'ri.",
    subscription_active: "Obuna to'langan (faol): sinovni uzaytirib bo'lmaydi.",
    no_subscription: "Bu do'konda hali obuna yo'q: avval sinov boshlang.",
    invoice_not_payable: "Hisob-faktura allaqachon to'langan yoki bekor qilingan.",
    invoice_in_progress: "Bu hisob-faktura bo'yicha Payme / Click to'lovi jarayonda. Birozdan keyin urining.",
    not_found: 'Topilmadi.',
    conflict: "Holat o'zgargan. Sahifani yangilab, qayta urining.",
  }
  return map[e.code] ?? `Xato (${e.status}${e.code ? `: ${e.code}` : ''}).`
}
