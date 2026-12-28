import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createMemoryHistory, createRouter } from 'vue-router'
import { api, ApiError, errorText, request, setLoggedOutHandler, type AdminMe } from '../lib/api'
import { ago, dt, maskKey, silence, uzs } from '../lib/format'
import { can, ready, session, setMe } from '../lib/session'
import { makeRouter } from '../router'
import Login from '../pages/Login.vue'
import Home from '../pages/Home.vue'
import Customers from '../pages/Customers.vue'
import CustomerCard from '../pages/CustomerCard.vue'
import Alerts from '../pages/Alerts.vue'
import Fleet from '../pages/Fleet.vue'
import Audit from '../pages/Audit.vue'
import Admins from '../pages/Admins.vue'

const NOW = Date.parse('2026-12-28T10:00:00Z')
const iso = (secondsAgo: number) => new Date(NOW - secondsAgo * 1000).toISOString()

const owner: AdminMe = { id: 'a1', email: 'ops@example.uz', name: 'Ops', role: 'owner', totp_enabled: true, totp_required: true, last_login_at: null }
const readonly: AdminMe = { ...owner, id: 'a2', email: 'ro@example.uz', role: 'readonly' }

const tenant = {
  shop_id: 'lic-abc', registered: true, name: '<b>Baraka</b>', status: 'active', plan_code: 'dokon', business_type: 'grocery',
  notes: 'eslatma', owner_phone: '+998901234567', created_at: iso(3600), devices: 1, last_seen: iso(90000),
  open_alerts: 2, open_critical: 1, sales_7d: 120, revenue_7d_uzs: 3450000, updated_at: null,
}
const plans = [{ code: 'dokon', name: "Do'kon", price_uzs: 149000, period_days: 30 }]
const alert = {
  id: 7, rule: 'device_silent_24h', severity: 'critical', shop_id: 'lic-abc', shop_name: 'Baraka', device_id: 'kassa-1',
  fingerprint: 'f', first_seen: iso(7200), last_seen: iso(60), resolved_at: null, details: { hours: 25 }, acked_at: null,
  last_notified_at: null, notifications: 1,
}
const fleet = {
  generated_at: iso(0), server_open_alerts: {},
  shops: [{
    shop_id: 'lic-abc', name: 'Baraka', last_seen: iso(90000), versions: ['v1.2.0'], open_alerts: { critical: 1, warn: 0, info: 0 },
    devices: [
      { device_id: 'kassa-1', kassa_no: 1, kind: 'kassa', version: 'v1.2.0', first_seen: iso(999999), last_seen: iso(90000), heartbeat_at: iso(90000), pending: 3, failed: 1, last_backup_at: '', quick_check_ok: true, revoked: false },
      { device_id: 'phone-1', kassa_no: 0, kind: 'other', version: '', first_seen: iso(999), last_seen: iso(30), heartbeat_at: null, pending: 0, failed: 0, last_backup_at: '', quick_check_ok: null, revoked: false },
    ],
  }],
}
const card = {
  tenant, statuses: ['lead', 'trial', 'active', 'past_due', 'suspended', 'churned'], plans,
  devices: [{ device_id: 'kassa-1', kassa_no: 1, app_version: 'v1.2.0', first_seen: iso(999999), last_seen: iso(90000),
    heartbeat: { last_seen: iso(90000), version: 'v1.2.0', pending: 3, failed: 1, last_backup_at: '', quick_check_ok: true, kassa_no: 1, printer_status: 'offline', free_disk_bytes: 5 * 1024 ** 3, last_error: 'printer yo‘q' } }],
  licenses: [{ id: 'lk_1', kind: 'license', plan_code: '', status: 'active', starts_at: iso(9999), expires_at: iso(-86400 * 20), device_limit: 2, devices: 1, key_last4: 'WXYZ', notes: '', created_at: iso(99999) }],
  registry_licenses: [{ key: 'BARI-AAAA-BBBB-WXYZ', key_last4: 'WXYZ', customer: 'Baraka', status: 'active', max_devices: 2, activations: 1, valid_until: iso(-86400 * 20), created_at: iso(99999) }],
  registry_trials: [], license_info: { state: 'active', plan: 'license', ends_at: iso(-86400 * 20), days_left: 20 },
  modules: { business_type: 'grocery', configured: false, modules: {}, effective: ['pack_units', 'nasiya'], updated_at: '',
    registry: [{ code: 'pack_units', kind: 'general' }, { code: 'nasiya', kind: 'general' }, { code: 'serials', kind: 'soon' }], defaults: { grocery: ['pack_units'], cafe: [] } },
  alerts: [alert], sync_rejections: [{ device_id: 'kassa-1', rejected: 4, created_at: iso(600) }],
  audit: [{ id: 3, at: iso(100), actor: 'admin:ops@example.uz', action: 'tenant.update', tenant_id: 'lic-abc', details: { status: 200 } }],
}

function json(status: number, body: unknown, headers: Record<string, string> = {}) {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json', ...headers } })
}

type Handler = (url: string, init: RequestInit) => Response | undefined
let fetchMock: ReturnType<typeof vi.fn>
function routeFetch(h: Handler) {
  fetchMock.mockImplementation(async (url: string, init: RequestInit = {}) => h(url, init) ?? json(404, { error: 'not_found' }))
}

const defaultRoutes: Handler = (url) => {
  if (url.startsWith('/api/v1/admin/tenants/')) return json(200, card)
  if (url.startsWith('/api/v1/admin/tenants')) return json(200, { generated_at: iso(0), tenants: [tenant, { ...tenant, shop_id: 'trial-x', name: 'Yangi', registered: false, status: 'trial', devices: 0, last_seen: null, created_at: iso(86400) }], plans, statuses: card.statuses })
  if (url.startsWith('/api/v1/admin/fleet')) return json(200, fleet)
  if (url.startsWith('/api/v1/admin/alerts')) return json(200, { status: 'open', alerts: [alert] })
  if (url.startsWith('/api/v1/admin/audit')) return json(200, { entries: card.audit })
  if (url.startsWith('/api/v1/admin/users')) return json(200, { admins: [{ ...owner, disabled: false, created_at: iso(1000) }, { ...readonly, totp_enabled: false, disabled: false, created_at: iso(500) }] })
  return undefined
}

async function mountPage(comp: any, props: Record<string, unknown> = {}, path = '/') {
  const router = createRouter({
    history: createMemoryHistory('/admin/'),
    routes: [
      { path: '/', component: { template: '<div id="home"/>' } },
      { path: '/kirish', name: 'login', component: { template: '<div id="login"/>' } },
      { path: '/mijozlar', component: { template: '<div/>' } },
      { path: '/mijozlar/:shop', component: { template: '<div/>' } },
      { path: '/:p(.*)*', component: { template: '<div/>' } },
    ],
  })
  router.push(path)
  await router.isReady()
  const w = mount(comp, { props, global: { plugins: [router] } })
  await flushPromises()
  await flushPromises()
  return { w, router }
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] })
  vi.setSystemTime(NOW)
  fetchMock = vi.fn()
  vi.stubGlobal('fetch', fetchMock)
  routeFetch(defaultRoutes)
  setMe(owner)
})
afterEach(() => {
  vi.unstubAllGlobals()
  vi.useRealTimers()
  setLoggedOutHandler(null)
})

describe('format', () => {
  it('formats money, ages, dates and keys', () => {
    expect(uzs(3450000)).toBe("3 450 000 so'm")
    expect(uzs(null)).toBe('—')
    expect(ago(null)).toBe('hech qachon')
    expect(ago(iso(10), NOW)).toBe('hozirgina')
    expect(ago(iso(300), NOW)).toBe('5 daqiqa oldin')
    expect(ago(iso(7200), NOW)).toBe('2 soat oldin')
    expect(ago(iso(90000), NOW)).toBe('1 kun oldin')
    expect(silence(iso(60), NOW)).toBe('ok')
    expect(silence(iso(7200), NOW)).toBe('warn')
    expect(silence(iso(90000), NOW)).toBe('bad')
    expect(silence(null, NOW)).toBe('none')
    expect(dt('2026-12-28T09:05:00Z')).toBe('28.12.2026 14:05')
    expect(maskKey('BARI-AAAA-BBBB-WXYZ', 'WXYZ')).toBe('BARI-••••-••••-WXYZ')
    expect(maskKey('', 'WXYZ')).toBe('••••-WXYZ')
  })
})

describe('session and api', () => {
  it('knows roles and the TOTP gate', () => {
    expect(can('owner', owner)).toBe(true)
    expect(can('support', readonly)).toBe(false)
    expect(can('readonly', readonly)).toBe(true)
    expect(ready({ ...owner, totp_enabled: false })).toBe(false)
    expect(ready({ ...owner, totp_enabled: false, totp_required: false })).toBe(true)
    expect(ready(null)).toBe(false)
  })

  it('sends JSON for state changes and reports a lost session', async () => {
    routeFetch(() => json(401, { error: 'not_logged_in' }))
    const lost = vi.fn()
    setLoggedOutHandler(lost)
    await expect(api.patchTenant('lic a/b', { notes: 'x' })).rejects.toBeInstanceOf(ApiError)
    const [url, init] = fetchMock.mock.calls[0]
    expect(url).toBe('/api/v1/admin/tenants/lic%20a%2Fb')
    expect(init.method).toBe('PATCH')
    expect(init.credentials).toBe('same-origin')
    expect((init.headers as Record<string, string>)['Content-Type']).toBe('application/json')
    expect(JSON.parse(init.body as string)).toEqual({ notes: 'x' })
    expect(lost).toHaveBeenCalledTimes(1)
    // a failed sign-in is not a lost session
    await expect(request('POST', '/auth/login', {})).rejects.toBeInstanceOf(ApiError)
    expect(lost).toHaveBeenCalledTimes(1)
  })

  it('maps errors to Uzbek text', () => {
    expect(errorText(new ApiError(401, 'invalid_credentials'))).toContain("noto'g'ri")
    expect(errorText(new ApiError(0, 'network'))).toContain('aloqa')
    expect(errorText(new ApiError(429, 'too_many_attempts', 120))).toContain('2 daqiqadan')
    expect(errorText(new ApiError(418, 'teapot'))).toContain('418')
  })
})

describe('router guard', () => {
  it('sends a signed-out visitor to /kirish and keeps the target', async () => {
    session.checked = false
    routeFetch((url) => (url === '/api/v1/admin/auth/me' ? json(401, { error: 'not_logged_in' }) : undefined))
    const router = makeRouter(createMemoryHistory('/admin/'))
    await router.push('/mijozlar')
    expect(router.currentRoute.value.name).toBe('login')
    expect(router.currentRoute.value.query.next).toBe('/mijozlar')
  })

  it('keeps non-owners away from Adminlar', async () => {
    setMe(readonly)
    const router = makeRouter(createMemoryHistory('/admin/'))
    await router.push('/adminlar')
    expect(router.currentRoute.value.name).toBe('home')
  })
})

describe('Kirish', () => {
  it('asks for the TOTP code after the password, then signs in', async () => {
    setMe(null)
    let calls = 0
    routeFetch((url, init) => {
      if (url !== '/api/v1/admin/auth/login') return undefined
      calls++
      const body = JSON.parse(init.body as string)
      if (!body.totp_code) return json(401, { error: 'totp_required' })
      return json(200, { admin: owner })
    })
    const { w, router } = await mountPage(Login, {}, '/kirish')
    await w.find('#email').setValue('ops@example.uz')
    await w.find('#password').setValue('owner-password-123')
    await w.find('form').trigger('submit')
    await flushPromises()
    expect(w.find('#code').exists()).toBe(true)
    await w.find('#code').setValue('123456')
    await w.find('form').trigger('submit')
    await flushPromises()
    expect(calls).toBe(2)
    expect(session.me?.email).toBe('ops@example.uz')
    expect(router.currentRoute.value.path).toBe('/')
  })

  it('shows the wrong-password message', async () => {
    setMe(null)
    routeFetch(() => json(401, { error: 'invalid_credentials' }))
    const { w } = await mountPage(Login, {}, '/kirish')
    await w.find('#email').setValue('ops@example.uz')
    await w.find('#password').setValue('nope')
    await w.find('form').trigger('submit')
    await flushPromises()
    expect(w.find('[role=alert]').text()).toContain("noto'g'ri")
  })

  it('walks a new admin through TOTP enrolment', async () => {
    setMe({ ...owner, totp_enabled: false })
    routeFetch((url) => {
      if (url === '/api/v1/admin/auth/totp/setup') return json(200, { secret: 'JBSWY3DPEHPK3PXP', otpauth_url: 'otpauth://totp/x' })
      if (url === '/api/v1/admin/auth/totp/verify') return json(200, { ok: true, admin: owner })
      return undefined
    })
    const { w, router } = await mountPage(Login, {}, '/kirish')
    expect(w.find('[data-test=totp-enrol]').exists()).toBe(true)
    await w.find('[data-test=totp-enrol] button').trigger('click')
    await flushPromises()
    expect(w.find('[data-test=totp-secret]').text()).toBe('JBSWY3DPEHPK3PXP')
    await w.find('#setup-code').setValue('654321')
    await w.find('[data-test=totp-enrol] form').trigger('submit')
    await flushPromises()
    expect(session.me?.totp_enabled).toBe(true)
    expect(router.currentRoute.value.path).toBe('/')
  })
})

describe('pages', () => {
  it('Bosh sahifa counts customers, silent kassas, critical alerts and new shops', async () => {
    const { w } = await mountPage(Home)
    const text = w.text()
    expect(text).toContain('Mijozlar')
    expect(text).toContain('Jim kassalar (24 soat+)')
    const values = w.findAll('.text-3xl').map((n) => n.text())
    expect(values).toEqual(['2', '1', '1', '2'])
    expect(text).toContain('Kassa 1')
  })

  it('Mijozlar lists every customer and escapes names', async () => {
    const { w } = await mountPage(Customers, {}, '/mijozlar')
    expect(w.text()).toContain('<b>Baraka</b>')
    expect(w.find('b').exists()).toBe(false)
    expect(w.text()).toContain('trial-x')
    expect(w.text()).toContain("Ro'yxatda yo'q")
    expect(w.text()).toContain("3 450 000 so'm")
  })

  it('Mijoz kartasi shows devices, licenses, modules, alerts and audit', async () => {
    const { w } = await mountPage(CustomerCard, { shop: 'lic-abc' }, '/mijozlar/lic-abc')
    const text = w.text()
    expect(text).toContain('Kassa 1')
    expect(text).toContain('offline')
    expect(text).toContain('printer yo‘q')
    expect(text).toContain('BARI-••••-••••-WXYZ')
    expect(text).not.toContain('BARI-AAAA-BBBB-WXYZ')
    expect(text).toContain('Uzaytirish')
    expect(text).toContain('Bekor qilish')
    expect(text).toContain('Blok / dona')
    expect(text).toContain('tenant.update')
    expect(text).toContain('Kassa 24 soatdan beri jim')
    expect(w.find('#c-notes').exists()).toBe(true)
  })

  it('Mijoz kartasi saves only changed fields', async () => {
    const patches: unknown[] = []
    routeFetch((url, init) => {
      if (init.method === 'PATCH') { patches.push(JSON.parse(init.body as string)); return json(200, { tenant }) }
      return defaultRoutes(url, init)
    })
    const { w } = await mountPage(CustomerCard, { shop: 'lic-abc' }, '/mijozlar/lic-abc')
    await w.find('#c-status').setValue('past_due')
    await w.find('#c-notes').setValue('qarz bor')
    await w.find('form').trigger('submit')
    await flushPromises()
    expect(patches).toEqual([{ status: 'past_due', notes: 'qarz bor' }])
  })

  it('readonly admins see the card without change controls', async () => {
    setMe(readonly)
    const { w } = await mountPage(CustomerCard, { shop: 'lic-abc' }, '/mijozlar/lic-abc')
    const text = w.text()
    expect(text).not.toContain('Saqlash')
    expect(text).not.toContain('Uzaytirish')
    expect(text).not.toContain("Diagnostika so'rash")
    expect((w.find('#c-status').element as HTMLSelectElement).disabled).toBe(true)
  })

  it('Ogohlantirishlar lists and acknowledges', async () => {
    let acked = false
    routeFetch((url, init) => {
      if (url === '/api/v1/admin/alerts/7/ack') { acked = true; return json(200, { ...alert, acked_at: iso(0), acked_by: 'ops@example.uz' }) }
      return defaultRoutes(url, init)
    })
    const { w } = await mountPage(Alerts)
    expect(w.text()).toContain('Kassa 24 soatdan beri jim')
    const btn = w.findAll('button').find((b) => b.text() === "Ko'rdim")
    expect(btn).toBeTruthy()
    await btn!.trigger('click')
    await flushPromises()
    expect(acked).toBe(true)
    expect(w.text()).toContain("Ko'rdi: ops@example.uz")
  })

  it('Qurilmalar filters silent kassas', async () => {
    const { w } = await mountPage(Fleet)
    expect(w.text()).toContain('kassa-1')
    expect(w.text()).toContain('phone-1')
    await w.find('#fl-f').setValue('silent')
    expect(w.text()).toContain('kassa-1')
    expect(w.text()).not.toContain('phone-1')
  })

  it('Audit and Adminlar render', async () => {
    const a = await mountPage(Audit)
    expect(a.w.text()).toContain('tenant.update')
    expect(a.w.text()).toContain('admin:ops@example.uz')
    const b = await mountPage(Admins)
    expect(b.w.text()).toContain('ro@example.uz')
    expect(b.w.text()).toContain('Yangi admin')
    expect(b.w.text()).toContain('Siz')
  })
})
