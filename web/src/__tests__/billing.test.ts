import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createMemoryHistory, createRouter } from 'vue-router'
import { createHead } from '@unhead/vue/client'
import {
  annualSaving, daysText, daysUntil, invoiceStatus, payButtons, planFeatures, priceLabel, safeLink, subscriptionState,
  type BillingSubscription, type PlanOffer,
} from '../lib/billing'
import { boError, shell } from '../lib/backoffice'
import { ApiError } from '../lib/api'
import Subscription from '../pages/kabinet/Subscription.vue'

const S = ' '
const NOW = Date.parse('2026-12-29T07:00:00Z')

const dokon: PlanOffer = { code: 'dokon', name: 'Do‘kon', monthly_uzs: 149000, annual_uzs: 1490000, limits: { max_kassas: 2, max_shops: 1, cloud: true } }
const bepul: PlanOffer = { code: 'bepul', name: 'Bepul', monthly_uzs: 0, annual_uzs: 0, limits: { max_kassas: 1, max_shops: 1, cloud: false } }
const tarmoq: PlanOffer = { code: 'tarmoq', name: 'Tarmoq', monthly_uzs: 199000, annual_uzs: 1990000, limits: { max_kassas: 5, min_shops: 2, max_shops: 10, cloud: true, price_per_shop: true } }

function sub(over: Partial<BillingSubscription> = {}): BillingSubscription {
  return {
    shop_id: 's1', plan_code: 'dokon', status: 'active', billing_cycle: 'monthly', period_start: '2026-12-01T00:00:00Z',
    period_end: '2027-01-08T07:00:00Z', grace_until: null, cancel_at_period_end: false, auto_renew: false,
    created_at: '2026-12-01T00:00:00Z', updated_at: '2026-12-01T00:00:00Z', ...over,
  }
}

describe('billing helpers', () => {
  it('maps every subscription status to Uzbek text, a colour and an explanation', () => {
    expect(subscriptionState(null, NOW)).toMatchObject({ text: 'Boshlanmagan', tone: 'mute' })
    const active = subscriptionState(sub(), NOW)
    expect(active).toMatchObject({ text: 'Faol', tone: 'good' })
    expect(active.explain).toContain('08.01.2027')
    expect(active.explain).toContain('10 kun qoldi')
    expect(subscriptionState(sub({ status: 'trialing', period_end: '2026-12-31T07:00:00Z' }), NOW)).toMatchObject({ text: 'Sinov', tone: 'warn' })
    expect(subscriptionState(sub({ status: 'trialing' }), NOW).tone).toBe('good')
    const late = subscriptionState(sub({ status: 'past_due', period_end: '2026-12-20T00:00:00Z', grace_until: '2027-01-03T00:00:00Z' }), NOW)
    expect(late).toMatchObject({ text: 'To‘lov kechikkan', tone: 'warn' })
    expect(late.explain).toContain('03.01.2027 gacha')
    const off = subscriptionState(sub({ status: 'suspended' }), NOW)
    expect(off).toMatchObject({ text: 'To‘xtatilgan', tone: 'bad' })
    expect(off.explain).toContain('bulut xizmatlari')
    expect(subscriptionState(sub({ status: 'canceled' }), NOW).text).toBe('Bekor qilingan')
    expect(subscriptionState(sub({ status: 'weird' }), NOW).text).toBe('weird')
  })
  it('counts days and labels invoices', () => {
    expect(daysUntil('2026-12-30T07:00:00Z', NOW)).toBe(1)
    expect(daysUntil(null, NOW)).toBeNull()
    expect(daysText(3)).toBe('3 kun qoldi')
    expect(daysText(0)).toBe('bugun tugaydi')
    expect(daysText(-2)).toBe('2 kun o‘tdi')
    expect(invoiceStatus('open')).toEqual({ text: 'To‘lanmagan', tone: 'warn' })
    expect(invoiceStatus('paid').text).toBe('To‘langan')
    expect(invoiceStatus('void').text).toBe('Bekor qilingan')
    expect(invoiceStatus('x').text).toBe('x')
  })
  it('formats plan prices, annual savings and features', () => {
    expect(priceLabel(dokon, 'monthly')).toBe(`149${S}000${S}so‘m${S}/${S}oy`)
    expect(priceLabel(dokon, 'annual')).toBe(`1${S}490${S}000${S}so‘m${S}/${S}yil`)
    expect(priceLabel(bepul, 'monthly')).toBe('Bepul')
    expect(priceLabel(tarmoq, 'monthly')).toContain('/ do‘kon')
    expect(annualSaving(dokon)).toBe(298000)
    expect(annualSaving(bepul)).toBe(0)
    expect(planFeatures(dokon.limits)).toEqual(['2 tagacha kassa', '1 ta do‘kon', 'Bulut: AI, telefon, veb-panel'])
    expect(planFeatures(bepul.limits)).toContain('Bulut xizmatlarisiz (faqat kassa)')
    expect(planFeatures(tarmoq.limits)).toContain('2–10 ta do‘kon')
  })
  it('offers only configured https checkout links', () => {
    expect(payButtons({ payme: 'https://checkout.paycom.uz/abc', click: null }).map((b) => b.provider)).toEqual(['payme'])
    expect(payButtons({ payme: null, click: null })).toEqual([])
    expect(payButtons({ payme: 'javascript:alert(1)', click: 'https://my.click.uz/services/pay?x=1' }).map((b) => b.provider)).toEqual(['click'])
    expect(safeLink('http://x')).toBeNull()
    expect(boError(new ApiError(409, 'invoice_in_progress'))).toMatch(/jarayon|amalga/)
  })
})

function json(status: number, body: unknown) {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
}
const lic = { state: 'active', plan: 'dokon', expires_at: null, days_left: null }
const meBody = { account_id: 'a1', phone: '+998901234567', shops: [{ shop_id: 's1', store_name: 'Baraka', license: lic, devices: { active: 1, limit: 2 } }] }
const openInv = {
  id: '0190a1b2-0000-7000-8000-000000000001', number: 'BB-2026-000007', shop_id: 's1', plan_code: 'dokon', billing_cycle: 'monthly',
  period_months: 1, amount_uzs: 149000, period_start: null, period_end: null, status: 'open', due_at: '2027-01-05T00:00:00Z',
  paid_at: null, provider: '', provider_txn_id: '', created_by: 'web:a1', created_at: '2026-12-28T10:00:00Z',
}
const paidInv = { ...openInv, id: '0190a1b2-0000-7000-8000-000000000002', number: 'BB-2026-000003', status: 'paid', paid_at: '2026-12-01T05:00:00Z', provider: 'bank' }

let fetchMock: ReturnType<typeof vi.fn>
beforeEach(() => {
  fetchMock = vi.fn()
  vi.stubGlobal('fetch', fetchMock)
  shell.status = 'ready'
  shell.me = JSON.parse(JSON.stringify(meBody))
  shell.shopId = 's1'
})
afterEach(() => vi.unstubAllGlobals())

async function mountPage() {
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:p(.*)*', component: { template: '<div/>' } }] })
  router.push('/kabinet/obuna')
  await router.isReady()
  const w = mount(Subscription, { global: { plugins: [router, createHead()] } })
  await flushPromises()
  return w
}

describe('Obuna page', () => {
  it('shows a suspended shop that the kassa keeps selling, plans, invoices and pays through the offered provider', async () => {
    const posts: unknown[] = []
    fetchMock.mockImplementation(async (url: string, init: RequestInit = {}) => {
      if (url.endsWith('/billing')) {
        return json(200, {
          subscription: sub({ status: 'suspended', period_end: '2026-12-01T00:00:00Z' }), plan: { code: 'dokon', name: 'Do‘kon', price_uzs: 149000, period_days: 30, limits: {} },
          cloud_allowed: false, grace_days: 14, plans: [bepul, dokon, tarmoq], providers: { payme: true, click: false },
        })
      }
      if (url.endsWith('/billing/invoices') && init.method === 'POST') {
        posts.push(JSON.parse(init.body as string))
        return json(201, { invoice: { ...openInv, billing_cycle: 'annual', period_months: 12, amount_uzs: 1490000 }, pay_links: { payme: 'https://checkout.paycom.uz/bT1x', click: null } })
      }
      if (url.endsWith('/billing/invoices')) return json(200, { invoices: [openInv, paidInv] })
      if (url.includes('/pay-links')) return json(200, { invoice: openInv, pay_links: { payme: null, click: 'https://my.click.uz/services/pay?service_id=1' } })
      return json(404, { error: 'not_found' })
    })
    const w = await mountPage()
    expect(w.find('[data-test=status]').text()).toBe('To‘xtatilgan')
    expect(w.find('[data-test=kassa-note]').text()).toContain('sotishda davom etadi')
    expect(w.find('[data-test=plan-name]').text()).toBe('Do‘kon')
    expect(w.find('[data-test=plan-bepul]').text()).toContain('To‘lov kerak emas')
    expect(w.find('[data-test=create-bepul]').exists()).toBe(false)
    expect(w.find('[data-test=invoices]').text()).toContain('BB-2026-000007')
    expect(w.find('[data-test=invoices]').text()).toContain('Bank o‘tkazmasi')
    expect(w.find(`[data-test=pay-${paidInv.id}]`).exists()).toBe(false)
    expect(w.find('[data-test=bank-note]').exists()).toBe(true)

    // annual = 10 months
    await w.find('[data-test=cycle-annual]').trigger('click')
    expect(w.find('[data-test=plan-dokon] [data-test=price]').text()).toContain('1' + S + '490' + S + '000')
    await w.find('[data-test=create-dokon]').trigger('click')
    await flushPromises()
    expect(posts).toEqual([{ plan_code: 'dokon', billing_cycle: 'annual' }])
    expect(w.find('[data-test=link-payme]').attributes('href')).toBe('https://checkout.paycom.uz/bT1x')
    expect(w.find('[data-test=link-click]').exists()).toBe(false)

    // an existing open invoice: only the providers the server returns
    await w.find(`[data-test=pay-${openInv.id}]`).trigger('click')
    await flushPromises()
    expect(w.find('[data-test=link-payme]').exists()).toBe(false)
    expect(w.find('[data-test=link-click]').attributes('target')).toBe('_blank')
  })

  it('explains bank transfer when no online provider is configured', async () => {
    fetchMock.mockImplementation(async (url: string) => {
      if (url.endsWith('/billing')) return json(200, { subscription: null, plan: null, cloud_allowed: true, grace_days: 14, plans: [dokon], providers: { payme: false, click: false } })
      if (url.endsWith('/billing/invoices')) return json(200, { invoices: [openInv] })
      if (url.includes('/pay-links')) return json(200, { invoice: openInv, pay_links: { payme: null, click: null } })
      return json(404, {})
    })
    const w = await mountPage()
    expect(w.find('[data-test=status]').text()).toBe('Boshlanmagan')
    await w.find(`[data-test=pay-${openInv.id}]`).trigger('click')
    await flushPromises()
    expect(w.find('[data-test=no-online]').text()).toContain('Bank o‘tkazmasi')
  })

  it('shows an error with retry for a server failure', async () => {
    fetchMock.mockImplementation(async () => json(500, { error: 'internal_error' }))
    const w = await mountPage()
    expect(w.find('[role=alert]').exists()).toBe(true)
    expect(w.text()).toContain('Qayta urinish')
  })
})
