/// <reference types="vite/client" />
import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import { createMemoryHistory, createRouter } from 'vue-router'
import { buildValues, renderDoc, stripNotes, substitute, versionDate } from '../legal/engine'
import { isPublishable, missingFields } from '../legal/gate'
import { LEGAL_VERSION, OPERATOR, OPTIONAL_PARAMS, PARAMS, type Operator } from '../legal/operator'
import { SHARTLAR } from '../legal/shartlar'
import { MAXFIYLIK } from '../legal/maxfiylik'

const filledOp = (o: Partial<Operator> = {}): Operator => ({
  ...OPERATOR, ready: true, legalForm: 'yatt', legalFormLabel: '', name: 'Test Nomi', inn: '123456789', address: 'Toshkent, Test ko‘chasi 1', email: 'a@b.uz', phone: '+998900000000', telegram: '@t', registeredAt: '', bank: '', ...o,
})
const filledParams = () => Object.fromEntries(Object.keys(PARAMS).map((k) => [k, OPTIONAL_PARAMS.includes(k) ? '' : '7']))
const flat = (d: ReturnType<typeof renderDoc>) => JSON.stringify(d.sections)

describe('operator gate', () => {
  it('shipped config is not ready while required fields are empty', () => {
    const required = [OPERATOR.name, OPERATOR.inn, OPERATOR.address, OPERATOR.email]
    if (required.some((v) => !v.trim())) expect(OPERATOR.ready).toBe(false)
    expect(isPublishable()).toBe(false)
  })
  it('ready=true is still not publishable with an empty required field, empty param or draft version', () => {
    const v = '2026-12-20'
    expect(isPublishable(filledOp(), filledParams(), v)).toBe(true)
    for (const f of ['name', 'inn', 'address', 'email'] as const) {
      expect(isPublishable(filledOp({ [f]: ' ' }), filledParams(), v)).toBe(false)
      expect(missingFields(filledOp({ [f]: '' }), filledParams())).toContain(f)
    }
    expect(isPublishable(filledOp(), { ...filledParams(), SUD: '' }, v)).toBe(false)
    expect(isPublishable(filledOp(), filledParams(), '2026-12-19-draft')).toBe(false)
    expect(isPublishable(filledOp({ ready: false }), filledParams(), v)).toBe(false)
    expect(isPublishable(filledOp({ legalForm: 'other' }), filledParams(), v)).toBe(false)
  })
})

describe('rendering', () => {
  it('strips lawyer notes', () => {
    expect(stripNotes('Matn. [YURIST TEKSHIRSIN: 21-modda; x] Davomi [QAROR: SLA] .')).toBe('Matn. Davomi.')
    expect(stripNotes('A [YANGILANADI - x] B')).toBe('A B')
  })
  it('substitutes and leaves unknown placeholders detectable', () => {
    expect(substitute('{{A}} {{B}}', { A: 'x' })).toBe('x {{B}}')
  })
  it('varies wording by legal form', () => {
    const text = (o: Partial<Operator>) => flat(renderDoc(SHARTLAR, buildValues(filledOp(o), filledParams(), '2026-12-20')))
    expect(text({ legalForm: 'yatt' })).toContain('Yakka tartibdagi tadbirkor')
    expect(text({ legalForm: 'mchj' })).toContain("Mas'uliyati cheklangan jamiyat")
    expect(text({ legalForm: 'other', legalFormLabel: 'Xususiy korxona' })).toContain('Xususiy korxona')
    expect(text({ name: 'Baraka MChJ' })).toContain('Baraka MChJ')
  })
  it('leaves no placeholders or notes in ready mode, optional parts omitted', () => {
    for (const d of [SHARTLAR, MAXFIYLIK]) {
      const r = renderDoc(d, buildValues(filledOp({ telegram: '', phone: '' }), filledParams(), '2026-12-20'))
      const s = flat(r)
      expect(r.unresolved).toEqual([])
      expect(s).not.toContain('{{')
      expect(s).not.toMatch(/YURIST|QAROR|QORALAMA/)
      expect(s).not.toContain('Telegram:')
    }
  })
  it('unfilled params stay detectable', () => {
    const r = renderDoc(SHARTLAR, buildValues(filledOp(), { ...filledParams(), SUD: '' }, '2026-12-20'))
    expect(r.unresolved).toContain('{{SUD}}')
  })
  it('formats the date', () => { expect(versionDate('2026-12-19-draft')).toBe('19 dekabr 2026'); expect(LEGAL_VERSION).toMatch(/^\d{4}-/) })
})

describe('sync with docs/legal drafts', () => {
  const drafts = import.meta.glob('../../../docs/legal/*-draft.md', { query: '?raw', import: 'default', eager: true }) as Record<string, string>
  const headings = (f: string) => drafts[`../../../docs/legal/${f}`].split('\n')
    .filter((l: string) => /^## \d+\./.test(l)).map((l: string) => l.replace(/^## \d+\.\s*/, '').replace(/\s*\([^)]*\)\s*$/, '').trim())
  const clean = (t: string) => t.replace(/\s*\([^)]*\)\s*$/, '').trim()
  it.each([['shartlar-draft.md', SHARTLAR], ['maxfiylik-draft.md', MAXFIYLIK]] as const)('%s sections match', (f, doc) => {
    expect(doc.sections.map((s) => clean(s.title))).toEqual(headings(f))
  })
})

describe('/royxat consent', () => {
  async function mountRegister(live: boolean) {
    const { vi } = await import('vitest')
    vi.resetModules()
    vi.doMock('../legal', () => ({ legalLive: live }))
    const Register = (await import('../pages/Register.vue')).default
    const { createHead } = await import('@unhead/vue/client')
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:p(.*)*', component: { template: '<div/>' } }] })
    await router.push('/royxat'); await router.isReady()
    return mount(Register, { global: { plugins: [router, createHead()] } })
  }
  it('shows no checkbox while documents are not live', async () => {
    const w = await mountRegister(false)
    expect(w.find('input[type=checkbox]').exists()).toBe(false)
    expect(w.find('a[href="/shartlar"]').exists() && w.find('a[href="/maxfiylik"]').exists()).toBe(true)
  })
  it('shows an unchecked required checkbox when live and blocks submit without it', async () => {
    const w = await mountRegister(true)
    const cb = w.find('input[type=checkbox]')
    expect(cb.exists()).toBe(true)
    expect((cb.element as HTMLInputElement).checked).toBe(false)
    expect(cb.attributes('required')).toBeDefined()
    expect(w.text()).toContain('Shartlar va maxfiylik siyosati bilan tanishdim va roziman')
    await w.find('#store').setValue('Baraka')
    await w.find('#phone').setValue('+998 90 123 45 67')
    await w.find('#password').setValue('Parol12345')
    await w.find('#repeat').setValue('Parol12345')
    await w.find('form').trigger('submit')
    await new Promise((r) => setTimeout(r, 0))
    expect(w.find('#reg-error').text()).toContain('rozilik')
  })
})
