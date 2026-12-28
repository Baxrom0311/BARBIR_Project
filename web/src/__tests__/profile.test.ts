import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createMemoryHistory, createRouter, RouterView } from 'vue-router'
import { defineComponent, h } from 'vue'
import { createHead } from '@unhead/vue/client'
import { boError, shell } from '../lib/backoffice'
import { ApiError } from '../lib/api'
import Partners from '../pages/kabinet/Partners.vue'
import PartyDetail from '../pages/kabinet/PartyDetail.vue'
import ProductEdit from '../pages/kabinet/ProductEdit.vue'
import ShopInfoForm from '../components/bo/ShopInfoForm.vue'
import QuickProductsEditor from '../components/bo/QuickProductsEditor.vue'

// Profile edits on the web: every save is ONE sync event the kassas apply (customer_upsert, supplier_upsert,
// shop_settings, quick_products, product tax fields). Edits send only what changed.

const Root = defineComponent({ render: () => h(RouterView) })
function json(status: number, body: unknown) {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
}
const lic = { state: 'trial', plan: 'x', expires_at: null, days_left: 9 }
const meBody = { account_id: 'a1', phone: '+998901234567', shops: [{ shop_id: 's1', store_name: 'Baraka', license: lic, devices: { active: 1, limit: 20 } }] }

async function mountAt(comp: any, path: string, routes: any[] = []) {
  const blank = { template: '<div/>' }
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/kirish', component: blank },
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
})
afterEach(() => vi.unstubAllGlobals())

const sent = (method: string) => fetchMock.mock.calls.filter((c) => c[1]?.method === method)
const body = (call: any[]) => JSON.parse(call[1].body)

const supplier = {
  id: 'sup1', name: 'Coca-Cola', phone: '+998 71 200 00 00', balance_uzs: 50000, created_at: '2026-12-01T00:00:00Z', updated_at: '2026-12-20T00:00:00Z',
  last_tx_at: '', notes: 'Har dushanba', deadline_at: '2027-01-15', profile_updated_at: '2026-12-20T10:00:00Z',
}

describe('Hamkorlar: create', () => {
  it('creates a customer with name, phone and notes and opens it', async () => {
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (init?.method === 'POST') return json(201, { party: { ...supplier, id: 'c9', name: 'Ali Valiyev', deadline_at: '' }, ledger: [], event_id: 'e1' })
      return json(200, { customers: [], suppliers: [] })
    })
    const { w, router } = await mountAt(Partners, '/kabinet/hamkorlar?tab=customers', [{ path: '/kabinet/hamkorlar', component: Partners }])
    await w.find('[data-test=new-party]').trigger('click')
    expect(w.find('[data-test=pf-deadline]').exists()).toBe(false) // customers have no payment deadline
    await w.find('[data-test=pf-name]').setValue('A')
    await w.find('[data-test=party-form]').trigger('submit')
    await flushPromises()
    expect(sent('POST')).toHaveLength(0)
    expect(w.find('[data-test=error]').text()).toMatch(/Nomini/)
    await w.find('[data-test=pf-name]').setValue('Ali Valiyev')
    await w.find('[data-test=pf-phone]').setValue('90 123 45 67')
    await w.find('[data-test=pf-notes]').setValue('Doimiy mijoz')
    await w.find('[data-test=party-form]').trigger('submit')
    await flushPromises()
    const post = sent('POST')[0]
    expect(String(post[0])).toBe('/api/v1/web/shops/s1/customers')
    expect(body(post)).toEqual({ name: 'Ali Valiyev', phone: '90 123 45 67', notes: 'Doimiy mijoz' })
    expect(router.currentRoute.value.fullPath).toBe('/kabinet/hamkor?tur=customers&id=c9')
  })

  it('shows the duplicate phone message from the server', async () => {
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) =>
      init?.method === 'POST' ? json(409, { error: 'phone_taken' }) : json(200, { suppliers: [] }))
    const { w } = await mountAt(Partners, '/kabinet/hamkorlar')
    await w.find('[data-test=new-party]').trigger('click')
    await w.find('[data-test=pf-name]').setValue('Pepsi')
    await w.find('[data-test=pf-deadline]').setValue('2027-02-01')
    await w.find('[data-test=party-form]').trigger('submit')
    await flushPromises()
    expect(body(sent('POST')[0])).toMatchObject({ name: 'Pepsi', deadline_at: '2027-02-01' })
    expect(w.find('[data-test=error]').text()).toMatch(/telefon/)
  })
})

describe('Hamkor: edit', () => {
  it('sends only the changed fields with the optimistic lock and shows the new deadline', async () => {
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) => {
      if (init?.method === 'PUT') return json(200, { party: { ...supplier, deadline_at: '', notes: 'Seshanba' }, ledger: [], event_id: 'e2' })
      return json(200, { party: supplier, ledger: [] })
    })
    const { w } = await mountAt(Root, '/kabinet/hamkor?tur=suppliers&id=sup1', [{ path: '/kabinet/hamkor', component: PartyDetail }])
    expect(w.find('[data-test=deadline]').text()).toContain('2027-01-15')
    expect((w.find('[data-test=pf-name]').element as HTMLInputElement).value).toBe('Coca-Cola')
    // nothing changed: no request
    await w.find('[data-test=party-form]').trigger('submit')
    await flushPromises()
    expect(sent('PUT')).toHaveLength(0)
    await w.find('[data-test=pf-notes]').setValue('Seshanba')
    await w.find('[data-test=pf-deadline]').setValue('')
    await w.find('[data-test=party-form]').trigger('submit')
    await flushPromises()
    const put = sent('PUT')[0]
    expect(String(put[0])).toBe('/api/v1/web/shops/s1/suppliers/sup1')
    expect(body(put)).toEqual({ notes: 'Seshanba', deadline_at: '', expected_updated_at: supplier.profile_updated_at })
    expect(w.find('[data-test=deadline]').exists()).toBe(false)
    expect(w.find('[data-test=notes]').text()).toBe('Seshanba')
  })

  it('explains a stale edit', async () => {
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) =>
      init?.method === 'PUT' ? json(409, { error: 'stale' }) : json(200, { party: supplier, ledger: [] }))
    const { w } = await mountAt(Root, '/kabinet/hamkor?tur=suppliers&id=sup1', [{ path: '/kabinet/hamkor', component: PartyDetail }])
    await w.find('[data-test=pf-name]').setValue('Coca-Cola Uz')
    await w.find('[data-test=party-form]').trigger('submit')
    await flushPromises()
    expect(w.findAll('[data-test=error]').some((e) => /boshqa joyda/.test(e.text()))).toBe(true)
  })
})

describe('Sozlamalar: do‘kon va chek ma’lumotlari', () => {
  const settings = { store_name: 'Baraka', store_phone: '', receipt_address: 'Chilonzor 5', receipt_tagline: '', receipt_footer: 'Rahmat!' }
  it('loads the settings and saves only the changed keys', async () => {
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) => {
      if (init?.method === 'PUT') {
        const sentSettings = JSON.parse(String(init.body)).settings
        return json(200, { settings: { ...settings, ...sentSettings, store_phone: '+998 71 200 00 00' }, stamps: {}, updated_at: 'x', updated_by: 'web:a1', event_id: 'e3' })
      }
      return json(200, { settings, stamps: {}, updated_at: '', updated_by: '' })
    })
    const { w } = await mountAt(ShopInfoForm, '/kabinet/sozlamalar')
    expect((w.find('[data-test=sf-name]').element as HTMLInputElement).value).toBe('Baraka')
    await w.find('[data-test=sf-name]').setValue('B')
    await w.find('[data-test=shop-form]').trigger('submit')
    await flushPromises()
    expect(sent('PUT')).toHaveLength(0)
    expect(w.find('[data-test=error]').text()).toMatch(/Do‘kon nomini/)
    await w.find('[data-test=sf-name]').setValue('Baraka')
    await w.find('[data-test=sf-phone]').setValue('71 200 00 00')
    await w.find('[data-test=sf-header]').setValue('Eng arzon narxlar')
    await w.find('[data-test=shop-form]').trigger('submit')
    await flushPromises()
    const put = sent('PUT')[0]
    expect(String(put[0])).toBe('/api/v1/web/shops/s1/settings')
    expect(body(put)).toEqual({ settings: { store_phone: '71 200 00 00', receipt_tagline: 'Eng arzon narxlar' } })
    expect((w.find('[data-test=sf-phone]').element as HTMLInputElement).value).toBe('+998 71 200 00 00')
    expect(w.find('[data-test=ok]').text()).toMatch(/Saqlandi/)
  })
})

describe('Sozlamalar: tezkor tovarlar', () => {
  it('adds a section, keeps the order and saves the whole layout with the lock', async () => {
    const layout = {
      groups: [{ id: 'g1', name: 'Non', position: 0, items: [{ product_id: 'p1', name: 'Qora non', barcode: '1', sale_price: 4000, active: true, missing: false }] }],
      updated_at: '2026-12-20T00:00:00Z', updated_by: 'kassa',
    }
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) => {
      if (init?.method === 'PUT') return json(200, { ...layout, updated_at: '2026-12-21T00:00:00Z', event_id: 'e4' })
      return json(200, layout)
    })
    const { w } = await mountAt(QuickProductsEditor, '/kabinet/sozlamalar')
    expect(w.findAll('[data-test=quick-group]')).toHaveLength(1)
    expect(w.find('[data-test=qg-item]').text()).toContain('Qora non')
    await w.find('[data-test=qg-new]').setValue('non')
    await w.find('[data-test=qg-add]').trigger('click')
    expect(w.find('[data-test=error]').text()).toMatch(/bor/)
    await w.find('[data-test=qg-new]').setValue('Sut mahsulotlari')
    await w.find('[data-test=qg-add]').trigger('click')
    expect(w.findAll('[data-test=quick-group]')).toHaveLength(2)
    await w.find('[data-test=qg-save]').trigger('click')
    await flushPromises()
    const put = sent('PUT')[0]
    expect(String(put[0])).toBe('/api/v1/web/shops/s1/quick-products')
    expect(body(put)).toEqual({
      groups: [{ id: 'g1', name: 'Non', items: ['p1'] }, { name: 'Sut mahsulotlari', items: [] }],
      expected_updated_at: '2026-12-20T00:00:00Z',
    })
  })
})

describe('Tovar: soliq maydonlari', () => {
  const product = {
    id: 'p1', name: 'Non', barcode: '4780000000501', pack_barcode: null, category: 'Non', sku: '', unit: 'dona', is_weighed: false,
    pack_qty: 1, stock_qty: 10, min_stock_qty: 0, min_qty: 0, max_qty: 0, cost_price: 3000, sale_price: 4000, pack_sale_price: null,
    is_marked: false, is_active: true, expiry_date: null, expiry_days: null, created_at: '2026-12-01T00:00:00Z', updated_at: '2026-12-20T10:00:00Z',
  }
  const routes = [{ path: '/kabinet/tovar', component: ProductEdit }]
  it('validates and sends MXIK, package code and VAT only when typed', async () => {
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) =>
      init?.method === 'PUT' ? json(200, { product: { ...product, mxik: '02202001001000000', package_code: '7', vat_percent: 12 }, event_id: 'e5' }) : json(200, product))
    const { w } = await mountAt(Root, '/kabinet/tovar?id=p1', routes)
    // untouched tax fields are not sent: the kassas keep their own codes
    await w.find('[data-test=product-form]').trigger('submit')
    await flushPromises()
    expect(body(sent('PUT')[0])).not.toHaveProperty('mxik')
    expect(body(sent('PUT')[0])).not.toHaveProperty('vat_percent')
    await w.find('[data-test=mxik]').setValue('123')
    await w.find('[data-test=product-form]').trigger('submit')
    await flushPromises()
    expect(sent('PUT')).toHaveLength(1)
    expect(w.find('[data-test=error]').text()).toMatch(/MXIK/)
    await w.find('[data-test=mxik]').setValue('02202001001000000')
    await w.find('[data-test=package-code]').setValue('7')
    await w.find('[data-test=vat]').setValue('12')
    await w.find('[data-test=product-form]').trigger('submit')
    await flushPromises()
    expect(body(sent('PUT')[1])).toMatchObject({ mxik: '02202001001000000', package_code: '7', vat_percent: 12 })
  })

  it('has Uzbek messages for the new server errors', () => {
    expect(boError(new ApiError(409, 'name_taken'))).toMatch(/hamkor/)
    expect(boError(new ApiError(400, 'invalid_mxik'))).toMatch(/17/)
    expect(boError(new ApiError(400, 'unknown_setting'))).toMatch(/vebdan/)
    expect(boError(new ApiError(400, 'invalid_groups'))).toMatch(/Bo‘lim/)
  })
})
