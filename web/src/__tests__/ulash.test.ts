import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createMemoryHistory, createRouter } from 'vue-router'
import { createHead } from '@unhead/vue/client'
import { normalizeDeviceCode } from '../lib/api'
import { safeNext } from '../lib/session'
import Ulash from '../pages/Ulash.vue'

function json(status: number, body: unknown) {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
}

const meBody = { account_id: 'a1', phone: '+998901234567', shops: [] }
const infoBody = {
  user_code: 'K7MQ2P', device_name: '<i>Kassa</i> 1', device_kind: 'pos', device_id_tail: '0001', ip: '9.9.x.x',
  requested_seconds_ago: 10, expires_in: 840,
  shops: [{ shop_id: 's1', store_name: 'Baraka' }, { shop_id: 's2', store_name: 'Filial' }],
  business_types: [{ code: 'grocery', name: 'Oziq-ovqat do‘koni' }, { code: 'cafe', name: 'Kafe / restoran' }],
  plans: [{ code: 'bepul', name: 'Bepul' }, { code: 'dokon', name: 'Do‘kon' }],
}

async function mountAt(path: string) {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/ulash', component: { template: '<div/>' } },
      { path: '/kirish', component: { template: '<div/>' } },
      { path: '/royxat', component: { template: '<div/>' } },
      { path: '/kabinet', component: { template: '<div/>' } },
    ],
  })
  router.push(path)
  await router.isReady()
  const w = mount(Ulash, { global: { plugins: [router, createHead()] } })
  await flushPromises()
  return { w, router }
}

let fetchMock: ReturnType<typeof vi.fn>
beforeEach(() => { fetchMock = vi.fn(); vi.stubGlobal('fetch', fetchMock) })
afterEach(() => vi.unstubAllGlobals())

describe('onboarding helpers', () => {
  it('normalizes kassa codes without ambiguous symbols', () => {
    expect(normalizeDeviceCode('k7m-q2p')).toBe('K7MQ2P')
    expect(normalizeDeviceCode(' K7M Q2P ')).toBe('K7MQ2P')
    expect(normalizeDeviceCode('K0MQ2P')).toBe('')
    expect(normalizeDeviceCode('K7MQ2')).toBe('')
    expect(normalizeDeviceCode(['K7MQ2P'])).toBe('')
  })
  it('only redirects back to the onboarding page', () => {
    expect(safeNext('/ulash?code=K7MQ2P')).toBe('/ulash?code=K7MQ2P')
    expect(safeNext('/ulash')).toBe('/ulash')
    expect(safeNext('//evil.example/ulash')).toBe('/kabinet')
    expect(safeNext('https://evil.example')).toBe('/kabinet')
    expect(safeNext('/ulash?code=x&next=//evil')).toBe('/kabinet')
    expect(safeNext(undefined)).toBe('/kabinet')
  })
})

describe('Ulash page', () => {
  it('asks a logged-out owner to sign up or log in and keeps the code', async () => {
    fetchMock.mockResolvedValue(json(401, { error: 'not_logged_in' }))
    const { w } = await mountAt('/ulash?code=K7MQ2P')
    expect(w.find('[data-test=login]').exists()).toBe(true)
    expect(w.text()).toContain('K7M Q2P')
    const hrefs = w.findAll('a').map((a) => decodeURIComponent(a.attributes('href') ?? ''))
    expect(hrefs).toContain('/royxat?next=/ulash?code=K7MQ2P')
    expect(hrefs).toContain('/kirish?next=/ulash?code=K7MQ2P')
  })

  it('shows the kassa, then approves into a new shop with type and plan', async () => {
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (url.endsWith('/me')) return json(200, meBody)
      if (url.includes('/device-codes?code=K7MQ2P')) return json(200, infoBody)
      if (url.endsWith('/device-codes/approve') && init?.method === 'POST') return json(200, { ok: true, shop_id: 's3', store_name: 'Yangi Kafe' })
      return json(404, { error: 'not_found' })
    })
    const { w } = await mountAt('/ulash?code=K7MQ2P')
    expect(w.find('[data-test=choose]').exists()).toBe(true)
    // server strings are text, never HTML
    expect(w.find('[data-test=device]').text()).toBe('<i>Kassa</i> 1')
    expect(w.find('[data-test=device] i').exists()).toBe(false)
    // nothing chosen yet: a hint, no request
    await w.find('form').trigger('submit')
    await flushPromises()
    expect(w.find('[role=alert]').text()).toContain('tanlang')
    expect(fetchMock.mock.calls.some((c) => String(c[0]).endsWith('/approve'))).toBe(false)

    await w.find('[data-test=shop-new]').setValue(true)
    await w.find('#newshop').setValue('Yangi Kafe')
    await w.find('[data-test=type-cafe]').setValue(true)
    await w.find('[data-test=plan-dokon]').setValue(true)
    await w.find('form').trigger('submit')
    await flushPromises()
    const call = fetchMock.mock.calls.find((c) => String(c[0]).endsWith('/device-codes/approve'))!
    expect(call[1].credentials).toBe('same-origin')
    expect(call[1].headers['Content-Type']).toBe('application/json')
    expect(JSON.parse(call[1].body)).toEqual({ code: 'K7MQ2P', store_name: 'Yangi Kafe', business_type: 'cafe', plan: 'dokon' })
    expect(w.find('[data-test=done]').text()).toContain('Yangi Kafe')
  })

  it('maps an expired code to a clear message and lets the owner type a new one', async () => {
    fetchMock.mockImplementation(async (url: string) => {
      if (url.endsWith('/me')) return json(200, meBody)
      return json(404, { error: 'invalid_or_expired' })
    })
    const { w } = await mountAt('/ulash?code=K7MQ2P')
    expect(w.find('[data-test=enter]').exists()).toBe(true)
    expect(w.find('[role=alert]').text()).toContain('muddati tugagan')
  })

  it('denies after a confirmation', async () => {
    fetchMock.mockImplementation(async (url: string) => {
      if (url.endsWith('/me')) return json(200, meBody)
      if (url.includes('/device-codes?code=')) return json(200, infoBody)
      if (url.endsWith('/device-codes/deny')) return json(200, { ok: true })
      return json(404, { error: 'not_found' })
    })
    const { w } = await mountAt('/ulash?code=K7MQ2P')
    await w.find('button.text-danger').trigger('click')
    await w.find('[data-test=deny]').trigger('click')
    await flushPromises()
    const call = fetchMock.mock.calls.find((c) => String(c[0]).endsWith('/device-codes/deny'))!
    expect(JSON.parse(call[1].body)).toEqual({ code: 'K7MQ2P' })
    expect(w.find('[data-test=denied]').exists()).toBe(true)
  })
})
