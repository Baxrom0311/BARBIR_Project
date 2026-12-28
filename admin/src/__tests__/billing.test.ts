import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createMemoryHistory, createRouter } from 'vue-router'
import { errorText, ApiError, type AdminMe } from '../lib/api'
import {
  billingCan, daysLabel, daysLeft, invoiceTone, markPaidProblem, planPrice, subTone, trialDaysProblem, SUB_STATUS_LABEL,
} from '../lib/billing'
import { setMe } from '../lib/session'
import Billing from '../pages/Billing.vue'
import BillingSection from '../components/BillingSection.vue'

const NOW = Date.parse('2026-12-29T07:00:00Z')
const owner: AdminMe = { id: 'a1', email: 'ops@example.uz', name: 'Ops', role: 'owner', totp_enabled: true, totp_required: true, last_login_at: null }
const support: AdminMe = { ...owner, id: 'a3', role: 'support' }
const readonly: AdminMe = { ...owner, id: 'a2', role: 'readonly' }

const plans = [
  { code: 'bepul', name: 'Bepul', price_uzs: 0, period_days: 30 },
  { code: 'dokon', name: "Do'kon", price_uzs: 149000, period_days: 30 },
]
const subA = {
  shop_id: 'lic-abc', plan_code: 'dokon', status: 'past_due', billing_cycle: 'monthly', period_start: '2026-11-20T00:00:00Z',
  period_end: '2026-12-20T00:00:00Z', grace_until: '2027-01-03T00:00:00Z', cancel_at_period_end: false, auto_renew: false,
  created_at: '2026-11-20T00:00:00Z', updated_at: '2026-12-20T00:00:00Z',
}
const subB = { ...subA, shop_id: 'trial-x', status: 'trialing', period_end: '2027-01-02T00:00:00Z', grace_until: null }
const inv = {
  id: '0190a1b2-0000-7000-8000-000000000001', number: 'BB-2026-000007', shop_id: 'lic-abc', plan_code: 'dokon', billing_cycle: 'monthly',
  period_months: 1, amount_uzs: 149000, period_start: null, period_end: null, status: 'open', due_at: '2027-01-05T00:00:00Z',
  paid_at: null, provider: '', provider_txn_id: '', created_by: 'web:a1', created_at: '2026-12-28T10:00:00Z',
}
const tenant = (shop_id: string, name: string) => ({
  shop_id, registered: true, name, status: 'active', plan_code: 'dokon', business_type: 'grocery', notes: '', owner_phone: '',
  created_at: null, devices: 1, last_seen: null, open_alerts: 0, open_critical: 0, sales_7d: 0, revenue_7d_uzs: 0, updated_at: null,
})

function json(status: number, body: unknown) {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
}
type Handler = (url: string, init: RequestInit) => Response | undefined
let fetchMock: ReturnType<typeof vi.fn>
const posts: { url: string; body: unknown }[] = []
const routes: Handler = (url, init) => {
  if (init.method === 'POST') {
    posts.push({ url, body: JSON.parse(init.body as string) })
    if (url.includes('/mark-paid')) return json(200, { invoice: { ...inv, status: 'paid' }, subscription: { ...subA, status: 'active' } })
    if (url.endsWith('/trial')) return json(200, { subscription: subB })
    if (url.endsWith('/plan')) return json(200, { subscription: subA })
    if (url.endsWith('/invoices')) return json(201, { invoice: inv, pay_links: { payme: null, click: null } })
  }
  if (url.startsWith('/api/v1/admin/billing/subscriptions')) return json(200, { subscriptions: url.includes('shop=lic-abc') ? [subA] : [subA, subB] })
  if (url.startsWith('/api/v1/admin/billing/invoices')) return json(200, { invoices: [inv] })
  if (url.startsWith('/api/v1/admin/tenants')) return json(200, { generated_at: '', tenants: [tenant('lic-abc', 'Baraka'), tenant('trial-x', 'Yangi')], plans, statuses: [] })
  return undefined
}
function routeFetch(h: Handler) {
  fetchMock.mockImplementation(async (url: string, init: RequestInit = {}) => h(url, init) ?? json(404, { error: 'not_found' }))
}

async function mountIt(comp: any, props: Record<string, unknown> = {}) {
  const router = createRouter({ history: createMemoryHistory('/admin/'), routes: [{ path: '/:p(.*)*', component: { template: '<div/>' } }] })
  router.push('/obunalar')
  await router.isReady()
  const w = mount(comp, { props, global: { plugins: [router] } })
  await flushPromises()
  await flushPromises()
  return w
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] })
  vi.setSystemTime(NOW)
  fetchMock = vi.fn()
  vi.stubGlobal('fetch', fetchMock)
  posts.length = 0
  routeFetch(routes)
  setMe(owner)
})
afterEach(() => {
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

describe('billing helpers', () => {
  it('maps statuses, days and prices', () => {
    expect(SUB_STATUS_LABEL.past_due).toBe("To'lov kechikkan")
    expect(subTone('active')).toBe('ok')
    expect(subTone('trialing')).toBe('brand')
    expect(subTone('past_due')).toBe('warn')
    expect(subTone('suspended')).toBe('bad')
    expect(subTone('x')).toBe('none')
    expect(invoiceTone('open')).toBe('warn')
    expect(invoiceTone('paid')).toBe('ok')
    expect(invoiceTone('void')).toBe('none')
    expect(daysLeft('2027-01-02T07:00:00Z', NOW)).toBe(4)
    expect(daysLeft(null, NOW)).toBeNull()
    expect(daysLabel(4)).toBe('4 kun qoldi')
    expect(daysLabel(0)).toBe('bugun')
    expect(daysLabel(-9)).toBe("9 kun o'tdi")
    expect(daysLabel(null)).toBe('—')
    expect(planPrice(149000, 'monthly')).toBe(149000)
    expect(planPrice(149000, 'annual')).toBe(1490000)
    expect(planPrice(0, 'annual')).toBe(0)
  })
  it('validates the dialogs and knows which role may do what', () => {
    expect(markPaidProblem('card', '')).toMatch(/usul/)
    expect(markPaidProblem('bank', 'x'.repeat(201))).toMatch(/200/)
    expect(markPaidProblem('cash', '')).toBe('')
    expect(trialDaysProblem(0)).not.toBe('')
    expect(trialDaysProblem(367)).not.toBe('')
    expect(trialDaysProblem(14)).toBe('')
    expect(billingCan('markPaid', owner)).toBe(true)
    expect(billingCan('markPaid', support)).toBe(false)
    expect(billingCan('extendTrial', support)).toBe(true)
    expect(billingCan('changePlan', support)).toBe(false)
    expect(billingCan('createInvoice', readonly)).toBe(false)
    expect(billingCan('view', readonly)).toBe(true)
    expect(errorText(new ApiError(409, 'subscription_active'))).toContain('faol')
  })
})

describe('Obunalar page', () => {
  it('lists subscriptions with shop names and filters by text', async () => {
    const w = await mountIt(Billing)
    expect(w.find('[data-test=sub-lic-abc]').text()).toContain('Baraka')
    expect(w.find('[data-test=sub-lic-abc]').text()).toContain("To'lov kechikkan")
    expect(w.find('[data-test=sub-trial-x]').text()).toContain('4 kun qoldi')
    await w.find('#b-q').setValue('baraka')
    expect(w.find('[data-test=sub-trial-x]').exists()).toBe(false)
  })

  it('lets an owner mark an invoice paid by bank with a note', async () => {
    const w = await mountIt(Billing)
    await w.find('[data-test=tab-invoices]').trigger('click')
    expect(w.find('[data-test="inv-BB-2026-000007"]').text()).toContain("149 000 so'm")
    await w.find('[data-test="mark-BB-2026-000007"]').trigger('click')
    expect(w.find('[data-test=billing-dialog]').exists()).toBe(true)
    await w.find('#bd-ref').setValue('  PP 1234  ')
    await w.find('[data-test=billing-dialog]').trigger('submit')
    await flushPromises()
    expect(posts).toEqual([{ url: `/api/v1/admin/billing/invoices/${inv.id}/mark-paid`, body: { method: 'bank', reference: 'PP 1234' } }])
    expect(w.find('[data-test=notice]').text()).toContain('BB-2026-000007')
    expect(w.find('[data-test=billing-dialog]').exists()).toBe(false)
  })

  it('extends a trial', async () => {
    const w = await mountIt(Billing)
    const btn = w.find('[data-test=sub-trial-x]').findAll('button').find((b) => b.text() === 'Sinov')
    await btn!.trigger('click')
    await w.find('#bd-days').setValue('7')
    await w.find('[data-test=billing-dialog]').trigger('submit')
    await flushPromises()
    expect(posts[0]).toEqual({ url: '/api/v1/admin/billing/shops/trial-x/trial', body: { days: 7 } })
  })

  it('hides actions the role cannot do', async () => {
    setMe(support)
    let w = await mountIt(Billing)
    let row = w.find('[data-test=sub-lic-abc]').text()
    expect(row).toContain('Hisob-faktura')
    expect(w.find('[data-test=sub-lic-abc]').findAll('button').map((b) => b.text())).toEqual(['Sinov', 'Hisob-faktura'])
    await w.find('[data-test=tab-invoices]').trigger('click')
    expect(w.find('[data-test="mark-BB-2026-000007"]').exists()).toBe(false)

    setMe(readonly)
    w = await mountIt(Billing)
    expect(w.find('[data-test=sub-lic-abc]').findAll('button')).toHaveLength(0)
    row = w.text()
    expect(row).toContain('Baraka')
  })

  it('shows a 403 as a friendly page and a 403 action inside the dialog', async () => {
    routeFetch((url, init) => (url.startsWith('/api/v1/admin/billing/') ? json(403, { error: 'forbidden_role' }) : routes(url, init)))
    const w = await mountIt(Billing)
    expect(w.find('[data-test=forbidden]').text()).toContain("Ruxsat yo'q")

    routeFetch((url, init) => (init.method === 'POST' ? json(403, { error: 'forbidden_role' }) : routes(url, init)))
    const w2 = await mountIt(Billing)
    await w2.find('[data-test=sub-lic-abc]').findAll('button').find((b) => b.text() === 'Tarif')!.trigger('click')
    await w2.find('[data-test=billing-dialog]').trigger('submit')
    await flushPromises()
    expect(w2.find('[data-test=dialog-error]').text()).toContain('huquqingiz')
  })
})

describe('tenant card billing section', () => {
  it('shows the subscription and invoices of one shop', async () => {
    const w = await mountIt(BillingSection, { shop: 'lic-abc', shopName: 'Baraka', plans })
    expect(fetchMock.mock.calls.some((c) => String(c[0]).includes('/billing/subscriptions?shop=lic-abc'))).toBe(true)
    expect(w.find('[data-test=billing-sub]').text()).toContain("To'lov kechikkan")
    expect(w.text()).toContain('BB-2026-000007')
    expect(w.find('[data-test=b-plan]').exists()).toBe(true)
    await w.find('[data-test=b-invoice]').trigger('click')
    await w.find('[data-test=billing-dialog]').trigger('submit')
    await flushPromises()
    expect(posts[0]).toEqual({ url: '/api/v1/admin/billing/shops/lic-abc/invoices', body: { plan_code: 'dokon', billing_cycle: 'monthly' } })
  })

  it('says so when billing is off on the server', async () => {
    routeFetch(() => json(501, { error: 'billing_requires_postgresql' }))
    const w = await mountIt(BillingSection, { shop: 'lic-abc', plans })
    expect(w.find('[data-test=billing-note]').text()).toContain('PostgreSQL')
    expect(w.find('[data-test=b-invoice]').exists()).toBe(false)
  })
})
