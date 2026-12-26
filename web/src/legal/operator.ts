import { CONTACT } from '../config'

export type LegalForm = 'yatt' | 'mchj' | 'other'

export interface Operator {
  /** Set to true ONLY after lawyer review AND filling every field below. */
  ready: boolean
  legalForm: LegalForm
  /** Only used when legalForm === 'other' (e.g. "Xususiy korxona"). */
  legalFormLabel: string
  name: string
  inn: string
  address: string
  email: string
  phone: string
  telegram: string
  registeredAt: string
  bank: string
}

export const OPERATOR: Operator = {
  ready: false,
  legalForm: 'yatt',
  legalFormLabel: '',
  name: '',
  inn: '',
  address: '',
  email: CONTACT.email,
  phone: CONTACT.phone,
  telegram: CONTACT.telegram,
  registeredAt: '',
  bank: '',
}

/**
 * Terms the lawyer/owner must decide (days, limits, tariffs...). Each key is a
 * {{PLACEHOLDER}} in src/legal/shartlar.ts or maxfiylik.ts. Empty = not decided.
 * Only QOSHIMCHA_CHORALAR may stay empty.
 */
export const PARAMS: Record<string, string> = {
  OGOHLANTIRISH_KUNLARI: '', // 3.6 notice before free features become paid
  MUDDAT_KUN: '', // 7.1 days to export/delete data on request
  TARIFLAR: '', // 10.1
  QQS: '', // 10.1
  HISOB_FAKTURA_TARTIBI: '', // 10.3
  AVTO_UZAYTIRISH: '', // 10.4
  QAYTARISH_SIYOSATI: '', // 10.5
  QAYTARISH_KUN: '', // 10.5
  EKSPORT_KUN: '', // 11.2
  OYLAR: '', // 12.1
  CHEKLOV: '', // 12.1 liability cap on the free tariff
  OZGARISH_KUN: '', // 13.1
  DAVO_KUN: '', // 14.2
  SUD: '', // 14.2
  SOROV_KUN: '', // privacy 9
  ZAXIRA_JOYI: '', // privacy 4
  TELEGRAM_JOYI: '', // privacy 5
  KUN_HISOB: '', // privacy 6
  KUN_DO_KON: '',
  KUN_ZAXIRA: '',
  KUN_JURNAL: '',
  QOSHIMCHA_CHORALAR: '', // optional
}
export const OPTIONAL_PARAMS = ['QOSHIMCHA_CHORALAR']

/** YYYY-MM-DD, optionally with a suffix. A "-draft" suffix blocks publishing. */
export const LEGAL_VERSION = '2026-12-19-draft'
