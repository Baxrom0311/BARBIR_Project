// Owner onboarding wizard (/kabinet/boshlash): steps, resume rule and the cabinet redirect rule. Pure helpers are
// covered by the unit tests; the page only wires them to the API.
//
// Steps: 1 do'kon -> 2 biznes turi -> 3 modullar -> 4 tarif -> 5 kassani ulash. Any step may be skipped, but only
// straight to step 5. The server state decides where to resume: no shop -> 1, shop with no saved module profile
// (configured = false) -> 2, configured -> 5.
//
// Redirect rule (Shell.vue): send the owner to the wizard only when the active shop is NOT configured AND it shows no
// sign of real use (no kassa seen, no sale). Shops that already sell keep the cabinet even if they never saved a
// module profile (every shop before the modules feature). At most one automatic redirect per shop per browser
// session, never after the owner finished or left the wizard, and never when a check fails: no loops.

import type { ShopInfo } from './api'
import { bo, type ModuleDef, type Modules } from './backoffice'
import type { BillingOverview } from './billing'

export type Step = 'shop' | 'type' | 'modules' | 'plan' | 'connect'
export const STEPS: Step[] = ['shop', 'type', 'modules', 'plan', 'connect']
export const STEP_TITLE: Record<Step, string> = {
  shop: 'Do‘kon', type: 'Biznes turi', modules: 'Modullar', plan: 'Tarif', connect: 'Kassani ulash',
}

export interface ResumeState {
  hasShop: boolean
  /** Module profile saved (modules endpoint `configured`); null = unknown (the check failed). */
  configured: boolean | null
  /** Just registered: start at step 1 so the owner can add the address and phone. */
  fresh?: boolean
}

/** Where the wizard opens. */
export function initialStep(s: ResumeState): Step {
  if (!s.hasShop || s.fresh) return 'shop'
  return s.configured ? 'connect' : 'type'
}

export function stepIndex(s: Step): number {
  return STEPS.indexOf(s)
}

export function nextStep(s: Step): Step {
  return STEPS[Math.min(stepIndex(s) + 1, STEPS.length - 1)]
}

export function prevStep(s: Step): Step | null {
  const i = stepIndex(s)
  return i > 0 ? STEPS[i - 1] : null
}

/** Moving back is always allowed, forward only one step at a time (after saving) or a skip straight to step 5. */
export function canGo(from: Step, to: Step): boolean {
  const a = stepIndex(from)
  const b = stepIndex(to)
  if (a < 0 || b < 0) return false
  return b <= a + 1 || to === 'connect'
}

// --- business types and modules --------------------------------------------------------------------------------

export interface BizType { code: string; name: string; text: string }
/** The five types of models.BusinessTypes, in display order. */
export const BUSINESS_TYPES: BizType[] = [
  { code: 'grocery', name: 'Oziq-ovqat va ichimlik', text: 'Blok / dona, tarozi, markirovka, nasiya, yaroqlilik muddati.' },
  { code: 'cafe', name: 'Kafe', text: 'Stollar, oshxona printeri, menyu qo‘shimchalari, retseptlar, ofitsiant.' },
  { code: 'fastfood', name: 'Fast-food', text: 'Tez buyurtma, oshxona, qo‘shimchalar (sous, katta / kichik), retseptlar.' },
  { code: 'clothing', name: 'Kiyim / poyabzal', text: 'O‘lcham va rang variantlari, almashtirish, mavsumiy chegirma.' },
  { code: 'building', name: 'Qurilish / xo‘jalik', text: 'Metr / kg, ulgurji narx, usta narxi, yetkazib berish, nasiya.' },
]
export const TYPE_NAME: Record<string, string> = Object.fromEntries(BUSINESS_TYPES.map((t) => [t.code, t.name]))

export const isCafeType = (t: string) => t === 'cafe' || t === 'fastfood'

/** Uzbek name and one-line description of each registry module. */
export const MODULE_TEXT: Record<string, [string, string]> = {
  pack_units: ['Blok / dona', 'Qadoq shtrix-kodi va blok narxi'],
  weighed: ['Tarozi tovarlari', 'Kg, litr, metr; vazn shtrix-kodi'],
  marking: ['Markirovka (Asl Belgisi)', 'DataMatrix, qayta sotishni bloklash'],
  nasiya: ['Nasiya', 'Mijoz qarzi va to‘lovlari'],
  suppliers_debt: ['Ta’minotchi qarzi', 'Qarz, to‘lov, muddat'],
  reorder: ['Buyurtma ro‘yxati', 'Minimal / maksimal qoldiq'],
  price_tags: ['Narx teglari', 'Teg chop etish'],
  expiry: ['Yaroqlilik muddati', 'Partiya muddati va ogohlantirish'],
  variants: ['Variantlar', 'O‘lcham / rang'],
  exchange: ['Almashtirish', 'Vozvrat + yangi sotuv'],
  seasonal_discounts: ['Mavsumiy chegirma', 'Kolleksiya bo‘yicha'],
  wholesale: ['Ulgurji narx', 'Narx guruhlari'],
  delivery: ['Yetkazib berish', 'Manzil va holat'],
  tables: ['Stollar', 'Ochiq hisob'],
  kitchen: ['Oshxona', 'Printer / ekran'],
  modifiers: ['Qo‘shimchalar', 'Menyu modifikatorlari'],
  recipes: ['Retseptlar', 'Xomashyo hisobdan chiqishi'],
  waiter: ['Ofitsiant', 'Xizmat haqi'],
  serials: ['Seriya raqami', 'IMEI, kafolat'],
}

/** The type the owner saved (cafe / fast-food included), else the resolved one. */
export function savedType(m: Pick<Modules, 'business_type' | 'chosen_type'>): string {
  return m.chosen_type || m.business_type || 'grocery'
}

/** Modules offered for a type: built general modules always, cafe modules only for cafe / fast-food. */
export function visibleModules(registry: ModuleDef[], type: string): ModuleDef[] {
  return registry.filter((d) => d.kind === 'general' || (d.kind === 'cafe' && isCafeType(type)))
}

/** The type's default set as switches over the visible modules. */
export function defaultSelection(registry: ModuleDef[], defaults: Record<string, string[]>, type: string): Record<string, boolean> {
  const def = defaults[type] ?? []
  const out: Record<string, boolean> = {}
  for (const d of visibleModules(registry, type)) out[d.code] = def.includes(d.code)
  return out
}

/** PUT body: every built module gets an explicit switch (hidden cafe modules off for a non-cafe type). */
export function modulesPayload(registry: ModuleDef[], type: string, selection: Record<string, boolean>): { business_type: string; modules: Record<string, boolean> } {
  const visible = new Set(visibleModules(registry, type).map((d) => d.code))
  const modules: Record<string, boolean> = {}
  for (const d of registry) if (d.kind !== 'soon') modules[d.code] = visible.has(d.code) && !!selection[d.code]
  return { business_type: type, modules }
}

// --- plan ----------------------------------------------------------------------------------------------------------

/** Choosing a paid plan creates an (unpaid) invoice; free plan or the current plan needs no call. Never forces payment. */
export function planAction(chosen: string, overview: BillingOverview | null): 'none' | 'invoice' {
  if (!overview || !chosen) return 'none'
  const offer = overview.plans.find((p) => p.code === chosen)
  if (!offer || !offer.monthly_uzs) return 'none'
  if (overview.subscription?.plan_code === chosen && overview.subscription.status !== 'canceled') return 'none'
  return 'invoice'
}

// --- redirect rule -------------------------------------------------------------------------------------------------

export interface ShopSignals {
  /** Modules endpoint `configured`; null = unknown. */
  configured: boolean | null
  activeDevices: number
  /** Kassas ever seen (devices list); null = unknown. */
  knownDevices: number | null
  /** At least one sale on the server; null = unknown. */
  hasSales: boolean | null
  /** The owner finished or left the wizard for this shop. */
  dismissed: boolean
  /** Already redirected once in this browser session. */
  redirected: boolean
}

/** True only when the shop is certainly new and unconfigured; any unknown signal keeps the cabinet. */
export function needsOnboarding(s: ShopSignals): boolean {
  if (s.dismissed || s.redirected) return false
  if (s.activeDevices > 0) return false
  if (s.configured !== false) return false
  if (s.knownDevices === null || s.knownDevices > 0) return false
  if (s.hasSales === null || s.hasSales) return false
  return true
}

const DONE_KEY = 'bz_onb_done:'
const SEEN_KEY = 'bz_onb_seen:'

function readStore(kind: 'local' | 'session', key: string): boolean {
  try { return (kind === 'local' ? localStorage : sessionStorage).getItem(key) === '1' } catch { return false }
}
function writeStore(kind: 'local' | 'session', key: string) {
  try { (kind === 'local' ? localStorage : sessionStorage).setItem(key, '1') } catch { /* private mode */ }
}

/** The owner finished or left the wizard: never redirect this shop again on this browser. */
export function markOnboardingDone(shopId: string) {
  if (shopId) writeStore('local', DONE_KEY + shopId)
}
export function onboardingDone(shopId: string): boolean {
  return readStore('local', DONE_KEY + shopId)
}
export function markRedirected(shopId: string) {
  if (shopId) writeStore('session', SEEN_KEY + shopId)
}

/** Collects the signals with as few calls as possible; a failed call is "unknown" (keeps the cabinet). */
export async function shouldOnboard(shop: ShopInfo): Promise<boolean> {
  const base: ShopSignals = {
    configured: null, activeDevices: shop.devices?.active ?? 0, knownDevices: null, hasSales: null,
    dismissed: onboardingDone(shop.shop_id), redirected: readStore('session', SEEN_KEY + shop.shop_id),
  }
  if (base.dismissed || base.redirected || base.activeDevices > 0) return false
  const api = bo(shop.shop_id)
  try {
    base.configured = (await api.modules()).configured
  } catch {
    return false
  }
  if (base.configured) return false
  const [dev, sales] = await Promise.all([
    api.devices().then((r) => (r.devices ?? []).length, () => null),
    api.sales({ limit: 1 }).then((r) => (r.sales ?? []).length > 0, () => null),
  ])
  return needsOnboarding({ ...base, knownDevices: dev, hasSales: sales })
}
