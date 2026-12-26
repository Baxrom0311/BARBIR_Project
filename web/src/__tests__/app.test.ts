import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createMemoryHistory, createRouter } from 'vue-router'
import { createHead } from '@unhead/vue/client'
import { formatUzPhone, isValidPassword, isValidUzPhone, passwordStrength, phoneToWire } from '../lib/validation'
import { ApiError, mapAuthError } from '../lib/api'
import { licenseBadge } from '../lib/license'
import Cabinet from '../pages/Cabinet.vue'
import Login from '../pages/Login.vue'

function json(status: number, body: unknown, headers: Record<string, string> = {}) {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json', ...headers } })
}
const meBody = {
  account_id: 'a1', phone: '+998901234567',
  shops: [{ shop_id: 's1', store_name: '<b>Baraka</b>', license: { state: 'trial', plan: 'x', expires_at: null, days_left: 5 }, devices: { active: 3, limit: 20 } }],
}

async function mountPage(comp: any) {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', component: { template: '<div/>' } },
      { path: '/kirish', component: { template: '<div id="login"/>' } },
      { path: '/kabinet', component: { template: '<div/>' } },
    ],
  })
  router.push('/kabinet')
  await router.isReady()
  const w = mount(comp, { global: { plugins: [router, createHead()] } })
  return { w, router }
}

let fetchMock: ReturnType<typeof vi.fn>
beforeEach(() => { fetchMock = vi.fn(); vi.stubGlobal('fetch', fetchMock) })
afterEach(() => vi.unstubAllGlobals())

describe('validation', () => {
  it('formats and validates UZ phones like the mobile app', () => {
    expect(formatUzPhone('')).toBe('+998 ')
    expect(formatUzPhone('901234567')).toBe('+998 90 123 45 67')
    expect(formatUzPhone('+998901234567999')).toBe('+998 90 123 45 67')
    expect(isValidUzPhone('+998 90 123 45 67')).toBe(true)
    expect(isValidUzPhone('+998 90 123 45')).toBe(false)
    expect(isValidUzPhone('+998 10 123 45 67')).toBe(false)
    expect(isValidUzPhone('+998 90 000 00 00')).toBe(false)
    expect(phoneToWire('90 123 45 67')).toBe('+998901234567')
  })
  it('validates password', () => {
    expect(isValidPassword('1234567')).toBe(false)
    expect(isValidPassword('12345678')).toBe(true)
    expect(passwordStrength('abc')).toBe(0)
    expect(passwordStrength('abcdefgh')).toBe(1)
    expect(passwordStrength('Abcdefg1')).toBe(2)
    expect(passwordStrength('Abcdefghij1!')).toBe(3)
  })
})

describe('auth error mapping', () => {
  it('maps codes to Uzbek messages', () => {
    expect(mapAuthError(new ApiError(401, 'invalid_credentials')).message).toMatch(/noto‘g‘ri/)
    expect(mapAuthError(new ApiError(409, 'phone_taken')).field).toBe('phone')
    expect(mapAuthError(new ApiError(0, 'network')).message).toMatch(/Internet/)
    expect(mapAuthError(new ApiError(429, 'too_many_attempts', 30)).message).toMatch(/30 soniya/)
    expect(mapAuthError(new ApiError(429, 'too_many_attempts', 300)).message).toMatch(/5 daqiqa/)
    expect(mapAuthError(new ApiError(503, 'busy', 5)).message).toMatch(/band/)
  })
})

describe('license badge', () => {
  const l = (state: any, days: number | null = null) => ({ state, plan: '', expires_at: null, days_left: days })
  it('renders each state', () => {
    expect(licenseBadge(l('trial', 12)).text).toBe('Sinov — 12 kun qoldi')
    expect(licenseBadge(l('trial', 2)).tone).toBe('warn')
    expect(licenseBadge(l('active')).text).toBe('Faol')
    expect(licenseBadge(l('expired')).text).toBe('Muddati tugagan')
    expect(licenseBadge(l('revoked')).text).toBe('Bekor qilingan')
    expect(licenseBadge(l('unknown')).text).toBe('Noma’lum')
  })
})

describe('Login page', () => {
  it('sends JSON with same-origin credentials and shows server error', async () => {
    fetchMock.mockImplementation(async (url: string) => (url.endsWith('/me') ? json(401, { error: 'not_logged_in' }) : json(401, { error: 'invalid_credentials' })))
    const { w } = await mountPage(Login)
    await flushPromises()
    await w.find('#phone').setValue('901234567')
    await w.find('#password').setValue('secret123')
    await w.find('form').trigger('submit')
    await flushPromises()
    const call = fetchMock.mock.calls.find((c) => String(c[0]).endsWith('/auth/login'))!
    expect(call[1].credentials).toBe('same-origin')
    expect(call[1].headers['Content-Type']).toBe('application/json')
    expect(JSON.parse(call[1].body)).toEqual({ phone: '+998901234567', password: 'secret123' })
    expect(w.find('[role=alert]').text()).toBe('Telefon yoki parol noto‘g‘ri.')
    expect((w.find('#password').element as HTMLInputElement).value).toBe('')
  })
})

describe('Cabinet', () => {
  it('redirects to /kirish when /me is 401', async () => {
    fetchMock.mockResolvedValue(json(401, { error: 'not_logged_in' }))
    const { router } = await mountPage(Cabinet)
    await flushPromises()
    expect(router.currentRoute.value.path).toBe('/kirish')
  })
  it('renders server strings as text with the license badge and device count', async () => {
    fetchMock.mockResolvedValueOnce(json(200, meBody))
    const { w } = await mountPage(Cabinet)
    await flushPromises()
    expect(w.text()).toContain('<b>Baraka</b>')
    expect(w.find('h3 b').exists()).toBe(false)
    expect(w.find('[data-test=badge]').text()).toBe('Sinov — 5 kun qoldi')
    expect(w.text()).toContain('3/20')
  })
  it('shows retry when the network fails', async () => {
    fetchMock.mockRejectedValueOnce(new TypeError('x'))
    const { w } = await mountPage(Cabinet)
    await flushPromises()
    expect(w.text()).toContain('Qayta urinish')
  })
  it('revoke needs inline confirmation then calls DELETE', async () => {
    const sessions = { sessions: [
      { id: 'd1', device_name: 'Kassa 1', kind: 'pos', created_at: '', last_seen: new Date().toISOString(), ip_masked: '10.0.*.*', via: 'qr' },
      { id: 'd2', device_name: 'Joriy', kind: 'phone', created_at: '', last_seen: '', ip_masked: '', via: '', current: true },
    ] }
    fetchMock.mockImplementation(async (url: string, init: RequestInit) => {
      if (init?.method === 'DELETE') return json(200, { ok: true })
      if (url.endsWith('/me')) return json(200, meBody)
      return json(200, sessions)
    })
    const { w } = await mountPage(Cabinet)
    await flushPromises()
    const btn = (label: string) => w.findAll('button').find((b) => b.text() === label)!
    await btn('Qurilmalar').trigger('click')
    await flushPromises()
    expect(w.findAll('button').filter((b) => b.text() === 'Uzish')).toHaveLength(1) // current session has no revoke
    await btn('Uzish').trigger('click')
    expect(fetchMock.mock.calls.some((c) => c[1]?.method === 'DELETE')).toBe(false)
    expect(w.text()).toContain('uzilsinmi')
    await btn('Bekor qilish').trigger('click')
    expect(w.text()).not.toContain('uzilsinmi')
    await btn('Uzish').trigger('click')
    await btn('Ha, uzish').trigger('click')
    await flushPromises()
    const del = fetchMock.mock.calls.find((c) => c[1]?.method === 'DELETE')!
    expect(del[0]).toBe('/api/v1/web/shops/s1/sessions/d1')
    expect(del[1].headers['Content-Type']).toBe('application/json')
  })
})
