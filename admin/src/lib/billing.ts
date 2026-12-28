// Subscription billing in the vendor panel: types of /api/v1/admin/billing/*, the role rules of each action (they
// mirror the server's adminGate roles, so a button is only shown when the call can succeed) and display helpers.
// Pure functions: covered by the unit tests.

import type { AdminMe, Role } from './api'
import { can } from './session'

export type SubStatus = 'trialing' | 'active' | 'past_due' | 'suspended' | 'canceled'
export type InvoiceStatus = 'draft' | 'open' | 'paid' | 'void'
export type Cycle = 'monthly' | 'annual'
export type Tone = 'ok' | 'warn' | 'bad' | 'info' | 'brand' | 'none'

export interface Subscription {
  shop_id: string; plan_code: string; status: SubStatus | string; billing_cycle: Cycle | string
  period_start: string; period_end: string; grace_until: string | null; cancel_at_period_end: boolean; auto_renew: boolean
  created_at: string; updated_at: string
}
export interface Invoice {
  id: string; number: string; shop_id: string; plan_code: string; billing_cycle: Cycle | string; period_months: number
  amount_uzs: number; period_start: string | null; period_end: string | null; status: InvoiceStatus | string; due_at: string
  paid_at: string | null; provider: string; provider_txn_id: string; created_by: string; created_at: string
}
export interface PayLinks { payme: string | null; click: string | null }

export const SUB_STATUSES: SubStatus[] = ['trialing', 'active', 'past_due', 'suspended', 'canceled']
export const INVOICE_STATUSES: InvoiceStatus[] = ['open', 'paid', 'void', 'draft']

export const SUB_STATUS_LABEL: Record<string, string> = {
  trialing: 'Sinov', active: 'Faol', past_due: "To'lov kechikkan", suspended: "To'xtatilgan", canceled: 'Bekor qilingan',
}
export const INVOICE_STATUS_LABEL: Record<string, string> = {
  draft: 'Qoralama', open: "To'lanmagan", paid: "To'langan", void: 'Bekor qilingan',
}
export const CYCLE_LABEL: Record<string, string> = { monthly: 'Oylik', annual: 'Yillik' }
export const METHOD_LABEL: Record<string, string> = { payme: 'Payme', click: 'Click', cash: 'Naqd', bank: "Bank o'tkazmasi" }

export function subTone(status: string): Tone {
  switch (status) {
    case 'active': return 'ok'
    case 'trialing': return 'brand'
    case 'past_due': return 'warn'
    case 'suspended': case 'canceled': return 'bad'
  }
  return 'none'
}

export function invoiceTone(status: string): Tone {
  if (status === 'paid') return 'ok'
  if (status === 'open') return 'warn'
  return 'none'
}

/** Whole days until iso (negative when past), null when missing. */
export function daysLeft(iso: string | null | undefined, now: number = Date.now()): number | null {
  if (!iso) return null
  const t = Date.parse(iso)
  if (!Number.isFinite(t)) return null
  return Math.ceil((t - now) / 86400000)
}

/** "5 kun qoldi" / "bugun" / "3 kun o'tdi" / "—". */
export function daysLabel(n: number | null): string {
  if (n === null) return '—'
  if (n > 0) return `${n} kun qoldi`
  if (n === 0) return 'bugun'
  return `${-n} kun o'tdi`
}

/** Minimum admin role of each billing action (the server's adminGate for the same route). */
export const ACTION_ROLE = {
  view: 'readonly', createInvoice: 'support', extendTrial: 'support', markPaid: 'owner', changePlan: 'owner',
} as const satisfies Record<string, Role>

export type BillingAction = keyof typeof ACTION_ROLE

export function billingCan(action: BillingAction, me: AdminMe | null = null): boolean {
  return me ? can(ACTION_ROLE[action], me) : can(ACTION_ROLE[action])
}

/** Annual = 10 months of the monthly price (billing.PriceFor); free plans have no price. */
export function planPrice(priceUZS: number, cycle: Cycle): number {
  if (!priceUZS || priceUZS <= 0) return 0
  return cycle === 'annual' ? priceUZS * 10 : priceUZS
}

/** Validates the mark-paid form; returns an Uzbek message or ''. */
export function markPaidProblem(method: string, reference: string): string {
  if (method !== 'cash' && method !== 'bank') return "To'lov usulini tanlang: naqd yoki bank."
  if ([...reference.trim()].length > 200) return 'Izoh 200 belgidan oshmasin.'
  return ''
}

/** Validates the trial days; returns an Uzbek message or ''. */
export function trialDaysProblem(days: number): string {
  if (!Number.isInteger(days) || days < 1 || days > 366) return "Kunlar soni 1 dan 366 gacha bo'lsin."
  return ''
}

/** Billing action dialogs of the panel. */
export type DialogKind = 'paid' | 'trial' | 'plan' | 'invoice'
