import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createMemoryHistory, createRouter } from 'vue-router'
import { createHead } from '@unhead/vue/client'
import { KASSA_DOWNLOAD_PAGE, KASSA_DOWNLOAD_URL, KASSA_MANIFEST_URL } from '../config'
import { parseInstallerManifest, sizeLabel } from '../lib/download'
import YuklabOlish from '../pages/YuklabOlish.vue'

const SHA = 'a'.repeat(64)

async function mountPage() {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/yuklab-olish', component: { template: '<div/>' } },
      { path: '/royxat', component: { template: '<div/>' } },
    ],
  })
  router.push('/yuklab-olish')
  await router.isReady()
  const w = mount(YuklabOlish, { global: { plugins: [router, createHead()] } })
  await flushPromises()
  return w
}

let fetchMock: ReturnType<typeof vi.fn>
beforeEach(() => { fetchMock = vi.fn(); vi.stubGlobal('fetch', fetchMock) })
afterEach(() => vi.unstubAllGlobals())

describe('download config', () => {
  it('points at the installer served by this site', () => {
    expect(KASSA_DOWNLOAD_URL).toBe('/yuklab-olish/BariBiz-Setup.exe')
    expect(KASSA_MANIFEST_URL).toBe('/yuklab-olish/BariBiz-Setup.json')
    expect(KASSA_DOWNLOAD_PAGE).toBe('/yuklab-olish')
  })
})

describe('installer manifest', () => {
  it('accepts the manifest written by build_installer.ps1', () => {
    const m = parseInstallerManifest(JSON.stringify({ version: '1.1.0', file: 'BariBiz-Setup.exe', sha256: SHA.toUpperCase(), size: 13002342 }))
    expect(m).toEqual({ version: '1.1.0', file: 'BariBiz-Setup.exe', sha256: SHA, size: 13002342 })
  })
  it('rejects HTML fallbacks and malformed values', () => {
    expect(parseInstallerManifest('<!doctype html><html></html>')).toBeNull()
    expect(parseInstallerManifest('null')).toBeNull()
    expect(parseInstallerManifest(JSON.stringify({ version: '1.1.0', sha256: 'abc' }))).toBeNull()
    expect(parseInstallerManifest(JSON.stringify({ version: '<b>x</b>', sha256: SHA }))).toBeNull()
  })
  it('formats the size in MB', () => {
    expect(sizeLabel(13002342)).toBe('12,4 MB')
    expect(sizeLabel(0)).toBe('')
  })
})

describe('/yuklab-olish page', () => {
  it('shows the download button, checksum, requirements, SmartScreen note and steps', async () => {
    fetchMock.mockResolvedValue(new Response(JSON.stringify({ version: '1.1.0', file: 'BariBiz-Setup.exe', sha256: SHA, size: 13002342 }), { status: 200 }))
    const w = await mountPage()
    expect(fetchMock.mock.calls[0][0]).toBe('/yuklab-olish/BariBiz-Setup.json')
    const btn = w.get('[data-test="download"]')
    expect(btn.attributes('href')).toBe('/yuklab-olish/BariBiz-Setup.exe')
    expect(btn.attributes('download')).toBeDefined()
    expect(w.get('[data-test="sha"]').text()).toContain(SHA)
    expect(w.get('[data-test="version"]').text()).toContain('1.1.0')
    expect(w.get('[data-test="version"]').text()).toContain('12,4 MB')
    const req = w.get('[data-test="requirements"]').text()
    expect(req).toContain('Windows 10 yoki 11')
    expect(req).toContain('1024×768')
    expect(w.get('[data-test="smartscreen"]').text()).toContain('Baribir ishga tushirish')
    const steps = w.findAll('[data-test="steps"] li')
    expect(steps).toHaveLength(4)
    expect(steps[0].text()).toContain('yuklab oling')
    expect(steps[1].text()).toContain('O‘rnating')
    expect(steps[2].text()).toContain('QR-kod chiqadi')
    expect(steps[3].text()).toContain('skanerlang')
  })

  it('keeps the button but hides the checksum when the manifest is missing (HTML fallback)', async () => {
    fetchMock.mockResolvedValue(new Response('<!doctype html><html></html>', { status: 200, headers: { 'Content-Type': 'text/html' } }))
    const w = await mountPage()
    expect(w.get('[data-test="download"]').attributes('href')).toBe('/yuklab-olish/BariBiz-Setup.exe')
    expect(w.find('[data-test="sha"]').exists()).toBe(false)
    expect(w.find('[data-test="sha-missing"]').exists()).toBe(true)
  })

  it('survives a network error', async () => {
    fetchMock.mockRejectedValue(new TypeError('offline'))
    const w = await mountPage()
    expect(w.find('[data-test="sha"]').exists()).toBe(false)
    expect(w.find('[data-test="sha-missing"]').exists()).toBe(true)
  })
})
