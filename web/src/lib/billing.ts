// Subscription billing for the owner cabinet (/kabinet/obuna): types of GET /web/shops/{shop}/billing and the
// invoice endpoints, plus pure display helpers (covered by the unit tests).
//
// POLICY shown to the owner: the kassa never stops selling because of an unpaid subscription. Only the cloud
// features (AI, phone and web edits) are paused while the subscription is suspended.

import { formatDate, formatSom, NBSP } from './format'

export type SubStatus = 'trialing' | 'active' | 'past_due' | 'suspended' | 'canceled'
export type InvoiceStatus = 'draft' | 'open' | 'paid' | 'void'
export type Cycle = 'monthly' | 'annual'

export interface BillingSubscription {
  shop_id: string; plan_code: string; status: SubStatus | string; billing_cycle: Cycle | string
  period_start: string; period_end: string; grace_until: string | null; cancel_at_period_end: boolean; auto_renew: boolean
  created_at: string; updated_at: string
}
export interface BillingPlan { code: string; name: string; price_uzs: number; period_days: number; limits: Record<string, unknown> }
export interface PlanOffer { code: string; name: string; monthly_uzs: number; annual_uzs: number; limits: Record<string, unknown> }
export interface BillingOverview {
  subscription: BillingSubscription | null; plan: BillingPlan | null; cloud_allowed: boolean; grace_days: number
  plans: PlanOffer[]; providers: { payme: boolean; click: boolean }
}
export interface Invoice {
  id: string; number: string; shop_id: string; plan_code: string; billing_cycle: Cycle | string; period_months: number
  amount_uzs: number; period_start: string | null; period_end: string | null; status: InvoiceStatus | string; due_at: string
  paid_at: string | null; provider: string; provider_txn_id: string; created_by: string; created_at: string
}
export interface PayLinks { payme: string | null; click: string | null }
export interface InvoiceWithLinks { invoice: Invoice; pay_links: PayLinks }

export type Tone = 'good' | 'warn' | 'bad' | 'mute'

export const STATUS_TEXT: Record<string, string> = {
  trialing: 'Sinov', active: 'Faol', past_due: 'To‘lov kechikkan', suspended: 'To‘xtatilgan', canceled: 'Bekor qilingan',
}

export const KASSA_KEEPS_SELLING = 'Kassa har qanday holatda sotishda davom etadi: savdolar serverga yuborilaveradi, hech narsa yo‘qolmaydi.'

/** Badge text, colour and a plain-Uzbek explanation of the subscription state. */
export function subscriptionState(sub: BillingSubscription | null, now = Date.now()): { text: string; tone: Tone; explain: string } {
  if (!sub) {
    return {
      text: 'Boshlanmagan', tone: 'mute',
      explain: 'Obuna hali boshlanmagan: bulut xizmatlari ochiq. Quyida tarif tanlab, hisob-faktura yarating.',
    }
  }
  const end = formatDate(sub.period_end)
  const left = daysUntil(sub.period_end, now)
  switch (sub.status) {
    case 'trialing':
      return {
        text: 'Sinov', tone: left !== null && left <= 3 ? 'warn' : 'good',
        explain: `Sinov davri ${end} gacha${left !== null ? ` (${daysText(left)})` : ''}. Davom ettirish uchun tarif tanlab to‘lang.`,
      }
    case 'active':
      return { text: 'Faol', tone: 'good', explain: `To‘langan davr ${end} gacha${left !== null ? ` (${daysText(left)})` : ''}.` }
    case 'past_due': {
      const g = sub.grace_until ? formatDate(sub.grace_until) : null
      return {
        text: 'To‘lov kechikkan', tone: 'warn',
        explain: `To‘langan davr ${end} da tugadi.${g ? ` ${g} gacha to‘lang:` : ' Tezroq to‘lang:'} undan keyin bulut xizmatlari (AI, telefon va vebdan tahrirlash) to‘xtatiladi.`,
      }
    }
    case 'suspended':
      return {
        text: 'To‘xtatilgan', tone: 'bad',
        explain: 'To‘lov qilinmagani uchun bulut xizmatlari (AI, telefon va vebdan tahrirlash) vaqtincha to‘xtatilgan. To‘lov tushishi bilan darhol tiklanadi.',
      }
    case 'canceled':
      return { text: 'Bekor qilingan', tone: 'bad', explain: 'Obuna bekor qilingan: bulut xizmatlari o‘chiq. Qayta boshlash uchun tarif tanlab to‘lang.' }
  }
  return { text: sub.status || '—', tone: 'mute', explain: '' }
}

export const INVOICE_STATUS: Record<string, { text: string; tone: Tone }> = {
  draft: { text: 'Qoralama', tone: 'mute' },
  open: { text: 'To‘lanmagan', tone: 'warn' },
  paid: { text: 'To‘langan', tone: 'good' },
  void: { text: 'Bekor qilingan', tone: 'mute' },
}

export function invoiceStatus(s: string): { text: string; tone: Tone } {
  return INVOICE_STATUS[s] ?? { text: s || '—', tone: 'mute' }
}

export const CYCLE_TEXT: Record<string, string> = { monthly: 'Oylik', annual: 'Yillik' }
export const PROVIDER_TEXT: Record<string, string> = { payme: 'Payme', click: 'Click', cash: 'Naqd', bank: 'Bank o‘tkazmasi' }

export function toneClass(t: Tone): string {
  return t === 'good' ? 'bg-brand-soft text-brand-ink' : t === 'warn' ? 'bg-warn-soft text-warn' : t === 'bad' ? 'bg-danger-soft text-danger' : 'bg-line/70 text-ink'
}

/** Whole days from now until iso (negative when past), or null for a missing date. */
export function daysUntil(iso: string | null | undefined, now = Date.now()): number | null {
  const t = iso ? Date.parse(iso) : NaN
  if (!Number.isFinite(t)) return null
  return Math.ceil((t - now) / 86400000)
}

export function daysText(n: number): string {
  if (n > 0) return `${n} kun qoldi`
  if (n === 0) return 'bugun tugaydi'
  return `${-n} kun o‘tdi`
}

/** Price of a plan for a cycle: "149 000 so‘m / oy", "1 490 000 so‘m / yil"; per-shop plans add "/ do‘kon". */
export function priceLabel(p: PlanOffer, cycle: Cycle): string {
  const amount = cycle === 'annual' ? p.annual_uzs : p.monthly_uzs
  if (!amount) return 'Bepul'
  const perShop = p.limits?.price_per_shop === true ? ` / do‘kon` : ''
  return `${formatSom(amount)}${NBSP}/${NBSP}${cycle === 'annual' ? 'yil' : 'oy'}${perShop}`
}

/** What an annual payment saves against 12 monthly ones (0 when not cheaper). */
export function annualSaving(p: PlanOffer): number {
  if (!p.monthly_uzs || !p.annual_uzs) return 0
  return Math.max(0, p.monthly_uzs * 12 - p.annual_uzs)
}

/** Short feature lines of a plan from its limits. */
export function planFeatures(limits: Record<string, unknown> | null | undefined): string[] {
  const l = limits ?? {}
  const out: string[] = []
  const n = (k: string) => (typeof l[k] === 'number' ? (l[k] as number) : null)
  if (n('max_kassas') !== null) out.push(`${n('max_kassas')} tagacha kassa`)
  if (n('min_shops') !== null && n('max_shops') !== null) out.push(`${n('min_shops')}–${n('max_shops')} ta do‘kon`)
  else if (n('max_shops') !== null) out.push(n('max_shops') === 1 ? '1 ta do‘kon' : `${n('max_shops')} tagacha do‘kon`)
  out.push(l.cloud === false ? 'Bulut xizmatlarisiz (faqat kassa)' : 'Bulut: AI, telefon, veb-panel')
  return out
}

/** Only real https checkout links are offered (anything else from the server is ignored). */
export function safeLink(u: string | null | undefined): string | null {
  return typeof u === 'string' && /^https:\/\/[^\s]+$/.test(u) ? u : null
}

/** Configured providers' checkout buttons for an invoice, in display order. */
export function payButtons(l: PayLinks | null | undefined): { provider: 'payme' | 'click'; label: string; url: string }[] {
  const out: { provider: 'payme' | 'click'; label: string; url: string }[] = []
  const p = safeLink(l?.payme)
  const c = safeLink(l?.click)
  if (p) out.push({ provider: 'payme', label: 'Payme orqali to‘lash', url: p })
  if (c) out.push({ provider: 'click', label: 'Click orqali to‘lash', url: c })
  return out
}

/** "Do‘kon · Yillik · 12 oy" */
export function invoiceTitle(inv: Invoice, plans: { code: string; name: string }[]): string {
  const name = plans.find((p) => p.code === inv.plan_code)?.name ?? inv.plan_code
  return `${name} · ${CYCLE_TEXT[inv.billing_cycle] ?? inv.billing_cycle} · ${inv.period_months} oy`
}
