import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createMemoryHistory, createRouter, RouterView } from 'vue-router'
import { defineComponent, h } from 'vue'
import { createHead } from '@unhead/vue/client'
import {
  canGo, defaultSelection, initialStep, markOnboardingDone, modulesPayload, needsOnboarding, nextStep, planAction, prevStep,
  savedType, visibleModules, type ShopSignals,
} from '../lib/onboarding'
import { shell, type ModuleDef } from '../lib/backoffice'
import type { BillingOverview } from '../lib/billing'
import Shell from '../pages/kabinet/Shell.vue'
import Boshlash from '../pages/kabinet/Boshlash.vue'
import Ulash from '../pages/Ulash.vue'

function json(status: number, body: unknown) {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
}

const registry: ModuleDef[] = [
  { code: 'pack_units', kind: 'general' }, { code: 'weighed', kind: 'general' }, { code: 'nasiya', kind: 'general' },
  { code: 'variants', kind: 'general' }, { code: 'tables', kind: 'cafe' }, { code: 'kitchen', kind: 'cafe' }, { code: 'serials', kind: 'soon' },
]
const defaults = { grocery: ['pack_units', 'weighed', 'nasiya'], cafe: ['tables', 'kitchen'], clothing: ['variants', 'nasiya'] }
const modulesView = (over: Record<string, unknown> = {}) => ({
  business_type: 'grocery', chosen_type: '', configured: false, modules: {}, effective: ['pack_units', 'weighed', 'nasiya'],
  registry, defaults, updated_at: '', ...over,
})
const lic = { state: 'trial', plan: 'bepul', expires_at: null, days_left: 14 }
const meNew = { account_id: 'a1', phone: '+998901234567', shops: [{ shop_id: 's1', store_name: 'Baraka', license: lic, devices: { active: 0, limit: 1 } }] }

const signals = (o: Partial<ShopSignals> = {}): ShopSignals => ({
  configured: false, activeDevices: 0, knownDevices: 0, hasSales: false, dismissed: false, redirected: false, ...o,
})

let fetchMock: ReturnType<typeof vi.fn>
beforeEach(() => {
  fetchMock = vi.fn()
  vi.stubGlobal('fetch', fetchMock)
  try { localStorage.clear(); sessionStorage.clear() } catch { /* ignore */ }
  shell.status = 'loading'
  shell.me = null
  shell.shopId = ''
})
afterEach(() => vi.unstubAllGlobals())

const calls = (part: string, method = 'GET') =>
  fetchMock.mock.calls.filter((c) => String(c[0]).includes(part) && (c[1]?.method ?? 'GET') === method)

describe('wizard state machine', () => {
  it('resumes from the server state', () => {
    expect(initialStep({ hasShop: false, configured: null })).toBe('shop')
    expect(initialStep({ hasShop: true, configured: false, fresh: true })).toBe('shop')
    expect(initialStep({ hasShop: true, configured: false })).toBe('type')
    expect(initialStep({ hasShop: true, configured: null })).toBe('type')
    expect(initialStep({ hasShop: true, configured: true })).toBe('connect')
  })
  it('walks forward one step, back freely and skips only to step 5', () => {
    expect(nextStep('shop')).toBe('type')
    expect(nextStep('plan')).toBe('connect')
    expect(nextStep('connect')).toBe('connect')
    expect(prevStep('shop')).toBeNull()
    expect(prevStep('modules')).toBe('type')
    expect(canGo('shop', 'type')).toBe(true)
    expect(canGo('shop', 'modules')).toBe(false)
    expect(canGo('shop', 'plan')).toBe(false)
    expect(canGo('type', 'connect')).toBe(true)
    expect(canGo('connect', 'shop')).toBe(true)
    expect(canGo('plan', 'type')).toBe(true)
  })
  it('preselects the type defaults and sends every built module', () => {
    expect(visibleModules(registry, 'grocery').map((d) => d.code)).toEqual(['pack_units', 'weighed', 'nasiya', 'variants'])
    expect(visibleModules(registry, 'fastfood').map((d) => d.code)).toContain('tables')
    expect(defaultSelection(registry, defaults, 'clothing')).toEqual({ pack_units: false, weighed: false, nasiya: true, variants: true })
    const sel = { ...defaultSelection(registry, defaults, 'grocery'), weighed: false, tables: true }
    expect(modulesPayload(registry, 'grocery', sel)).toEqual({
      business_type: 'grocery',
      modules: { pack_units: true, weighed: false, nasiya: true, variants: false, tables: false, kitchen: false },
    })
    expect(savedType({ business_type: 'grocery', chosen_type: 'cafe' })).toBe('cafe')
    expect(savedType({ business_type: 'clothing' })).toBe('clothing')
  })
  it('creates an invoice only for a new paid plan', () => {
    const o = {
      subscription: null, plan: null, cloud_allowed: true, grace_days: 14, providers: { payme: false, click: false },
      plans: [{ code: 'bepul', name: 'Bepul', monthly_uzs: 0, annual_uzs: 0, limits: {} }, { code: 'dokon', name: 'Do‘kon', monthly_uzs: 149000, annual_uzs: 1490000, limits: {} }],
    } as unknown as BillingOverview
    expect(planAction('bepul', o)).toBe('none')
    expect(planAction('dokon', o)).toBe('invoice')
    expect(planAction('dokon', null)).toBe('none')
    expect(planAction('dokon', { ...o, subscription: { plan_code: 'dokon', status: 'trialing' } } as unknown as BillingOverview)).toBe('none')
  })
})

describe('redirect rule', () => {
  it('sends only a certainly new, unconfigured shop to the wizard', () => {
    expect(needsOnboarding(signals())).toBe(true)
    expect(needsOnboarding(signals({ configured: true }))).toBe(false)
    expect(needsOnboarding(signals({ configured: null }))).toBe(false)
    expect(needsOnboarding(signals({ activeDevices: 1 }))).toBe(false)
    expect(needsOnboarding(signals({ knownDevices: 2 }))).toBe(false)
    expect(needsOnboarding(signals({ knownDevices: null }))).toBe(false)
    expect(needsOnboarding(signals({ hasSales: true }))).toBe(false)
    expect(needsOnboarding(signals({ hasSales: null }))).toBe(false)
    expect(needsOnboarding(signals({ dismissed: true }))).toBe(false)
    expect(needsOnboarding(signals({ redirected: true }))).toBe(false)
  })
})

const child = defineComponent({ render: () => h('div', { 'data-test': 'child' }, 'bosh') })
const Root = defineComponent({ render: () => h(RouterView) })
async function mountRoutes(path: string, comp: any = Root) {
  const blank = { template: '<div/>' }
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/kirish', component: blank },
      { path: '/ulash', component: blank },
      { path: '/kabinet/boshlash', component: blank },
      { path: '/kabinet', component: Shell, children: [{ path: '', component: child }, { path: 'dokonlar', component: child }] },
    ],
  })
  router.push(path)
  await router.isReady()
  const w = mount(comp, { global: { plugins: [router, createHead()] } })
  await settle()
  return { w, router }
}
async function settle() {
  for (let i = 0; i < 6; i++) await flushPromises()
}
/** Path the cabinet ends on when opened at path (the shell is unmounted afterwards so it cannot react to later cases). */
async function landing(path: string): Promise<string> {
  const { w, router } = await mountRoutes(path)
  const p = router.currentRoute.value.path
  w.unmount()
  shell.status = 'loading'
  return p
}

function shopApi(o: { me?: unknown; modules?: unknown; devices?: unknown[]; sales?: unknown[] } = {}) {
  fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
    const m = init?.method ?? 'GET'
    if (url.endsWith('/me')) return json(200, o.me ?? meNew)
    if (url.includes('/modules') && m === 'GET') return json(200, o.modules ?? modulesView())
    if (url.includes('/modules') && m === 'PUT') return json(200, modulesView({ configured: true, ...JSON.parse(String(init?.body)) }))
    if (url.includes('/devices')) return json(200, { devices: o.devices ?? [] })
    if (url.includes('/sales')) return json(200, { sales: o.sales ?? [], next_offset: null })
    if (url.includes('/settings') && m === 'GET') return json(200, { settings: { store_name: 'Baraka', store_phone: '', receipt_address: '', receipt_tagline: '', receipt_footer: '' }, stamps: {}, updated_at: '', updated_by: '' })
    if (url.includes('/settings') && m === 'PUT') return json(200, { settings: { store_name: 'Baraka', store_phone: '', receipt_address: 'Chilonzor', receipt_tagline: '', receipt_footer: '' }, stamps: {}, updated_at: '', updated_by: '', event_id: 'e' })
    if (url.includes('/billing') && m === 'GET') return json(404, { error: 'not_found' })
    return json(404, { error: 'not_found' })
  })
}

describe('cabinet shell redirect', () => {
  it('sends a new unconfigured shop to the wizard once per session', async () => {
    shopApi()
    const { w, router } = await mountRoutes('/kabinet')
    expect(router.currentRoute.value.path).toBe('/kabinet/boshlash')
    expect(router.currentRoute.value.query.shop).toBe('s1')
    w.unmount()
    shell.status = 'loading'
    // coming back (browser back / menu) never loops into the wizard again
    expect(await landing('/kabinet')).toBe('/kabinet')
  })
  it('keeps the cabinet for shops that already sell or were set up', async () => {
    shopApi({ sales: [{ id: 'x' }] })
    expect(await landing('/kabinet')).toBe('/kabinet')
    shopApi({ devices: [{ device_id: 'd1' }] })
    expect(await landing('/kabinet')).toBe('/kabinet')
    shopApi({ modules: modulesView({ configured: true }) })
    fetchMock.mockClear()
    expect(await landing('/kabinet')).toBe('/kabinet')
    expect(calls('/devices')).toHaveLength(0) // configured: no further checks
    shopApi({ me: { ...meNew, shops: [{ ...meNew.shops[0], devices: { active: 1, limit: 1 } }] } })
    fetchMock.mockClear()
    expect(await landing('/kabinet')).toBe('/kabinet')
    expect(calls('/modules')).toHaveLength(0) // a linked kassa: no check at all
  })
  it('never redirects after the wizard was finished, from Do‘konlarim, or when a check fails', async () => {
    markOnboardingDone('s1')
    shopApi()
    expect(await landing('/kabinet')).toBe('/kabinet')
    localStorage.clear()
    expect(await landing('/kabinet/dokonlar')).toBe('/kabinet/dokonlar')
    fetchMock.mockImplementation(async (url: string) => (url.endsWith('/me') ? json(200, meNew) : json(500, {})))
    expect(await landing('/kabinet')).toBe('/kabinet')
  })
})

describe('onboarding wizard page', () => {
  it('walks a new account through shop, type, modules, plan and the kassa step', async () => {
    shopApi()
    const { w, router } = await mountRoutes('/kabinet/boshlash?yangi=1', Boshlash)
    expect(w.find('[data-test=step-shop]').exists()).toBe(true)
    expect((w.find('[data-test=ob-name]').element as HTMLInputElement).value).toBe('Baraka')
    await w.find('[data-test=ob-address]').setValue('Chilonzor')
    await w.find('[data-test=ob-phone]').setValue('12')
    await w.find('form').trigger('submit')
    await settle()
    expect(w.find('[role=alert]').text()).toContain('Telefon')
    await w.find('[data-test=ob-phone]').setValue('')
    await w.find('form').trigger('submit')
    await settle()
    expect(JSON.parse(calls('/settings', 'PUT')[0][1].body)).toEqual({ settings: { receipt_address: 'Chilonzor' } })

    expect(w.find('[data-test=step-type]').exists()).toBe(true)
    await w.find('form').trigger('submit')
    await settle()
    expect(w.find('[role=alert]').text()).toContain('tanlang')
    await w.find('[data-test=ob-type-clothing]').setValue(true)
    await w.find('form').trigger('submit')
    await settle()

    expect(w.find('[data-test=step-modules]').exists()).toBe(true)
    expect((w.find('[data-test=ob-mod-variants]').element as HTMLInputElement).checked).toBe(true)
    expect((w.find('[data-test=ob-mod-pack_units]').element as HTMLInputElement).checked).toBe(false)
    expect(w.find('[data-test=ob-mod-tables]').exists()).toBe(false)
    await w.find('[data-test=ob-mod-nasiya]').setValue(false)
    await w.find('form').trigger('submit')
    await settle()
    expect(JSON.parse(calls('/modules', 'PUT')[0][1].body)).toEqual({
      business_type: 'clothing',
      modules: { pack_units: false, weighed: false, nasiya: false, variants: true, tables: false, kitchen: false },
    })

    expect(w.find('[data-test=step-plan]').exists()).toBe(true)
    expect(w.find('[data-test=plan-free]').exists()).toBe(true) // billing not enabled: free plan, no payment
    await w.find('form').trigger('submit')
    await settle()
    expect(calls('/billing/invoices', 'POST')).toHaveLength(0)

    expect(w.find('[data-test=step-connect]').exists()).toBe(true)
    await w.find('[data-test=finish]').trigger('click')
    await settle()
    expect(router.currentRoute.value.path).toBe('/kabinet')
    expect(localStorage.getItem('bz_onb_done:s1')).toBe('1')
  })
  it('resumes at the type step and skips only to the kassa step', async () => {
    shopApi()
    const { w } = await mountRoutes('/kabinet/boshlash', Boshlash)
    expect(w.find('[data-test=step-type]').exists()).toBe(true)
    await w.find('[data-test=skip]').trigger('click')
    await settle()
    expect(w.find('[data-test=step-connect]').exists()).toBe(true)
    expect(calls('/modules', 'PUT')).toHaveLength(0)
  })
  it('opens a configured shop on the kassa step', async () => {
    shopApi({ modules: modulesView({ configured: true, chosen_type: 'cafe' }) })
    const { w } = await mountRoutes('/kabinet/boshlash', Boshlash)
    expect(w.find('[data-test=step-connect]').exists()).toBe(true)
  })
})

describe('kassa linking keeps the saved type', () => {
  it('preselects the shop’s saved business type', async () => {
    const info = {
      user_code: 'K7MQ2P', device_name: 'Kassa 1', device_kind: 'pos', device_id_tail: '0001', ip: '9.9.x.x', requested_seconds_ago: 5, expires_in: 840,
      shops: [{ shop_id: 's1', store_name: 'Baraka' }],
      business_types: [{ code: 'grocery', name: 'Oziq-ovqat' }, { code: 'cafe', name: 'Kafe' }],
      plans: [{ code: 'bepul', name: 'Bepul' }],
    }
    fetchMock.mockImplementation(async (url: string) => {
      if (url.endsWith('/me')) return json(200, meNew)
      if (url.includes('/device-codes?code=')) return json(200, info)
      if (url.includes('/shops/s1/modules')) return json(200, modulesView({ configured: true, chosen_type: 'cafe' }))
      return json(404, {})
    })
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:p(.*)*', component: { template: '<div/>' } }] })
    router.push('/ulash?code=K7MQ2P')
    await router.isReady()
    const w = mount(Ulash, { global: { plugins: [router, createHead()] } })
    await settle()
    expect((w.find('[data-test=type-cafe]').element as HTMLInputElement).checked).toBe(true)
  })
})
