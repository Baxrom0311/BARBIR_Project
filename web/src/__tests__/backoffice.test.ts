import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createMemoryHistory, createRouter, RouterView } from 'vue-router'
import { defineComponent, h } from 'vue'
import { createHead } from '@unhead/vue/client'
import {
  formatDateTime, formatDelta, formatMilli, formatNum, formatQty, formatSom, formatStock, paymentLabel, parseIntInput, tashkentToday,
} from '../lib/format'
import { boError, exportUrl, qs, shell } from '../lib/backoffice'
import { ApiError } from '../lib/api'
import Shell from '../pages/kabinet/Shell.vue'
import Dashboard from '../pages/kabinet/Dashboard.vue'
import ProductEdit from '../pages/kabinet/ProductEdit.vue'
import Staff from '../pages/kabinet/Staff.vue'
import Subscription from '../pages/kabinet/Subscription.vue'

const S = '\u00a0'
const Root = defineComponent({ render: () => h(RouterView) })

function json(status: number, body: unknown) {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
}
const lic = { state: 'trial', plan: 'x', expires_at: null, days_left: 9 }
const meBody = {
  account_id: 'a1', phone: '+998901234567',
  shops: [
    { shop_id: 's1', store_name: 'Baraka', license: lic, devices: { active: 1, limit: 20 } },
    { shop_id: 's2', store_name: 'Filial', license: lic, devices: { active: 0, limit: 20 } },
  ],
}
const product = {
  id: 'p1', name: 'Pepsi 1L', barcode: '4780000000301', pack_barcode: null, category: 'Ichimliklar', sku: '', unit: 'dona', is_weighed: false,
  pack_qty: 6, stock_qty: 38, min_stock_qty: 4, min_qty: 0, max_qty: 0, cost_price: 7000, sale_price: 9000, pack_sale_price: 50000,
  is_marked: false, is_active: true, expiry_date: null, expiry_days: null, created_at: '2026-12-01T00:00:00Z', updated_at: '2026-12-20T10:00:00Z',
}

async function mountAt(comp: any, path: string, routes: any[] = []) {
  const blank = { template: '<div/>' }
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/kirish', component: { template: '<div id="login"/>' } },
      { path: '/ulash', component: blank },
      ...routes.map((r: any) => ({ component: blank, ...r })),
      { path: '/:rest(.*)*', component: blank },
    ],
  })
  router.push(path)
  await router.isReady()
  const w = mount(comp, { global: { plugins: [router, createHead()] } })
  await flushPromises()
  return { w, router }
}

let fetchMock: ReturnType<typeof vi.fn>
beforeEach(() => {
  fetchMock = vi.fn()
  vi.stubGlobal('fetch', fetchMock)
  shell.status = 'ready'
  shell.me = JSON.parse(JSON.stringify(meBody))
  shell.shopId = 's1'
  try { localStorage.clear() } catch { /* ignore */ }
})
afterEach(() => vi.unstubAllGlobals())

const calls = (part: string) => fetchMock.mock.calls.filter((c) => String(c[0]).includes(part))

describe('formatting helpers', () => {
  it('groups digits with no-break spaces and formats so‘m', () => {
    expect(formatNum(1234567)).toBe(`1${S}234${S}567`)
    expect(formatNum(0)).toBe('0')
    expect(formatNum(null)).toBe('—')
    expect(formatSom(12500)).toBe(`12${S}500${S}so‘m`)
    expect(formatSom(-5000)).toBe(`−5${S}000${S}so‘m`)
    expect(formatDelta(3)).toBe('+3')
    expect(formatDelta(-2)).toBe('−2')
  })
  it('shows stock as blok + dona like the desktop', () => {
    expect(formatStock(38, 6)).toEqual({ main: `6${S}blok + 2${S}dona`, total: `Jami: 38${S}dona` })
    expect(formatStock(36, 6).main).toBe(`6${S}blok`)
    expect(formatStock(4, 6).main).toBe(`4${S}dona`)
    expect(formatStock(10, 1).main).toBe(`10${S}dona`)
    expect(formatStock(-8, 6).main).toBe(`−1${S}blok + 2${S}dona`)
    expect(formatStock(1250, 1, 'kg').main).toBe(`1,25${S}kg`)
    expect(formatMilli(500)).toBe('0,5')
    expect(formatMilli(2000)).toBe('2')
    expect(formatQty(1500, 'litr')).toBe(`1,5${S}litr`)
    expect(formatQty(8)).toBe(`8${S}dona`)
  })
  it('parses typed money and quantities', () => {
    expect(parseIntInput('12 500')).toBe(12500)
    expect(parseIntInput('12 500 so‘m')).toBe(12500)
    expect(parseIntInput(' -3 ')).toBe(-3)
    expect(parseIntInput('1,5')).toBeNull()
    expect(parseIntInput('')).toBeNull()
    expect(parseIntInput('abc')).toBeNull()
    expect(parseIntInput(7)).toBe(7)
  })
  it('formats dates in Tashkent time and payment names', () => {
    expect(formatDateTime('2026-12-28T09:05:00Z')).toBe('28.12.2026 14:05')
    expect(formatDateTime('2026-12-28T20:30:00Z')).toBe('29.12.2026 01:30')
    expect(formatDateTime('nonsense')).toBe('—')
    expect(tashkentToday(Date.parse('2026-12-28T20:30:00Z'))).toBe('2026-12-29')
    expect(paymentLabel('cash')).toBe('Naqd')
    expect(paymentLabel('debt')).toBe('Nasiya')
    expect(paymentLabel('')).toBe('—')
  })
  it('builds query strings, export links and error messages', () => {
    expect(qs({ a: 1, b: '', c: undefined, d: 'x y' })).toBe('?a=1&d=x+y')
    expect(qs({})).toBe('')
    expect(exportUrl('s 1', 'sales', { period: '7d' })).toBe('/api/v1/web/shops/s%201/export/sales.csv?period=7d')
    expect(boError(new ApiError(409, 'barcode_taken'))).toMatch(/shtrix-kod/)
    expect(boError(new ApiError(0, 'network'))).toMatch(/Internet/)
    expect(boError(new Error('x'))).toMatch(/Xatolik/)
  })
})

describe('Cabinet shell', () => {
  const child = defineComponent({ render: () => h('div', { 'data-test': 'child' }, 'bosh') })
  it('goes to the login page when the session is gone', async () => {
    shell.status = 'loading'
    fetchMock.mockResolvedValue(json(401, { error: 'not_logged_in' }))
    const { router } = await mountAt(Root, '/kabinet', [{ path: '/kabinet', component: Shell, children: [{ path: '', component: child }] }])
    await flushPromises()
    expect(router.currentRoute.value.path).toBe('/kirish')
  })
  it('shows the menu, the page and a shop switcher that remembers the choice', async () => {
    shell.status = 'loading'
    shell.shopId = ''
    fetchMock.mockImplementation(async (url: string) => (url.endsWith('/me') ? json(200, meBody) : json(404, {})))
    const { w } = await mountAt(Root, '/kabinet', [{ path: '/kabinet', component: Shell, children: [{ path: '', component: child }] }])
    await flushPromises()
    expect(w.find('[data-test=child]').exists()).toBe(true)
    expect(w.text()).toContain('Tovarlar')
    expect(w.text()).toContain('Obuna')
    expect(shell.shopId).toBe('s1')
    await w.find('[data-test=shop-switch]').setValue('s2')
    expect(shell.shopId).toBe('s2')
    expect(localStorage.getItem('bz_shop')).toBe('s2')
  })
})

describe('Dashboard', () => {
  const dash = {
    from: '2026-12-28', to: '2026-12-28', revenue: 1250000, refunds: 0, net_revenue: 1250000, receipts: 48, refund_count: 0, avg_check: 26042,
    gross_profit: 310000, discounts: 0, cash: 900000, card: 350000, nasiya: 0, days: [{ date: '2026-12-28', revenue: 1250000, receipts: 48, profit: 310000 }],
    top_products: [{ product_id: 'p1', name: 'Pepsi 1L', qty: 20, revenue: 180000, profit: 40000, is_weighed: false }],
    low_stock_count: 3, customer_debt_uzs: 75000, supplier_debt_uzs: 0,
  }
  it('loads the selected shop and switches the period', async () => {
    fetchMock.mockImplementation(async () => json(200, dash))
    const { w } = await mountAt(Dashboard, '/kabinet')
    expect(calls('/shops/s1/dashboard?period=today')).toHaveLength(1)
    expect(w.find('[data-test=revenue]').text()).toBe(`1${S}250${S}000${S}so‘m`)
    expect(w.find('[data-test=receipts]').text()).toBe('48')
    expect(w.text()).toContain('Pepsi 1L')
    await w.findAll('button').find((b) => b.text() === '7 kun')!.trigger('click')
    await flushPromises()
    expect(calls('/shops/s1/dashboard?period=7d')).toHaveLength(1)
  })
  it('shows a retry on network failure', async () => {
    fetchMock.mockRejectedValue(new TypeError('offline'))
    const { w } = await mountAt(Dashboard, '/kabinet')
    expect(w.find('[role=alert]').text()).toMatch(/Internet/)
    expect(w.text()).toContain('Qayta urinish')
  })
})

describe('Product page', () => {
  const routes = [{ path: '/kabinet/tovar', component: ProductEdit }]
  it('creates a product with prices as integers and a pack cost divided per dona', async () => {
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) => (init?.method === 'POST' ? json(201, { product, event_id: 'e1' }) : json(404, {})))
    const { w, router } = await mountAt(Root, '/kabinet/tovar', routes)
    await w.find('[data-test=name]').setValue('Pepsi 1L')
    await w.find('[data-test=pack-qty]').setValue('6')
    await w.find('[data-test=sale-price]').setValue('9 000')
    await w.find('[data-test=cost]').setValue('42000')
    await w.findAll('button').find((b) => b.text() === '1 blok')!.trigger('click')
    await w.find('[data-test=product-form]').trigger('submit')
    await flushPromises()
    const post = fetchMock.mock.calls.find((c) => c[1]?.method === 'POST')!
    expect(String(post[0])).toBe('/api/v1/web/shops/s1/products')
    expect(post[1].credentials).toBe('same-origin')
    const body = JSON.parse(post[1].body)
    expect(body).toMatchObject({ name: 'Pepsi 1L', barcode: '', unit: 'dona', pack_qty: 6, sale_price: 9000, cost_price: 7000 })
    expect(body).not.toHaveProperty('stock_qty')
    expect(router.currentRoute.value.fullPath).toBe('/kabinet/tovar?id=p1')
    expect(w.find('[data-test=ok]').text()).toMatch(/Saqlandi/)
  })
  it('corrects stock only by a delta with a reason', async () => {
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (url.endsWith('/stock-adjust') && init?.method === 'POST') return json(200, { product: { ...product, stock_qty: 36 } })
      return json(200, product)
    })
    const { w } = await mountAt(Root, '/kabinet/tovar?id=p1', routes)
    expect(w.find('[data-test=stock]').text()).toBe(`6${S}blok + 2${S}dona`)
    await w.find('[data-test=minus]').trigger('click')
    await w.find('[data-test=adj-qty]').setValue('2')
    await w.find('[data-test=adjust-form]').trigger('submit')
    await flushPromises()
    const post = fetchMock.mock.calls.find((c) => String(c[0]).endsWith('/stock-adjust'))!
    expect(JSON.parse(post[1].body)).toEqual({ delta: -2, reason: 'Inventarizatsiya farqi' })
    expect(w.find('[data-test=stock]').text()).toBe(`6${S}blok`)
  })
  it('shows the server conflict message on a stale edit', async () => {
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) => (init?.method === 'PUT' ? json(409, { error: 'stale' }) : json(200, product)))
    const { w } = await mountAt(Root, '/kabinet/tovar?id=p1', routes)
    await w.find('[data-test=product-form]').trigger('submit')
    await flushPromises()
    const put = fetchMock.mock.calls.find((c) => c[1]?.method === 'PUT')!
    expect(JSON.parse(put[1].body).expected_updated_at).toBe(product.updated_at)
    expect(w.find('[data-test=error]').text()).toMatch(/boshqa joyda/)
  })
})

describe('Staff page', () => {
  it('needs a 4-digit PIN for a new person and never shows a stored one', async () => {
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) => {
      if (init?.method === 'POST') return json(201, { staff: { id: 'u1', full_name: 'Dilnoza', role: 'kassir', active: true, phone: '', max_discount_pct: 5, updated_at: '', has_pin: true } })
      return json(200, { staff: [] })
    })
    const { w } = await mountAt(Staff, '/kabinet/xodimlar')
    await w.find('[data-test=new-staff]').trigger('click')
    await w.find('[data-test=st-name]').setValue('Dilnoza')
    await w.find('[data-test=staff-form]').trigger('submit')
    await flushPromises()
    expect(fetchMock.mock.calls.some((c) => c[1]?.method === 'POST')).toBe(false)
    expect(w.find('[data-test=error]').text()).toMatch(/PIN/)
    await w.find('[data-test=st-pin]').setValue('1234')
    await w.find('[data-test=staff-form]').trigger('submit')
    await flushPromises()
    const post = fetchMock.mock.calls.find((c) => c[1]?.method === 'POST')!
    expect(JSON.parse(post[1].body)).toMatchObject({ full_name: 'Dilnoza', role: 'kassir', pin: '1234', max_discount_pct: 5 })
  })
})

describe('Subscription page', () => {
  it('says "Tez orada" while the server has no billing endpoint', async () => {
    fetchMock.mockResolvedValue(new Response('404 page not found', { status: 404 }))
    const { w } = await mountAt(Subscription, '/kabinet/obuna')
    expect(w.find('[data-test=soon]').text()).toContain('Tez orada')
    expect(w.find('[data-test=license]').text()).toBe('Sinov — 9 kun qoldi')
  })
})
