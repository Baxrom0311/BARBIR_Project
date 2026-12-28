// Display helpers (Uzbek Latin). Pure functions: covered by the unit tests.

export const STATUS_LABEL: Record<string, string> = {
  lead: 'Lid', trial: 'Sinov', active: 'Faol', past_due: "To'lov kechikkan", suspended: "To'xtatilgan", churned: 'Ketgan',
}
export const ROLE_LABEL: Record<string, string> = { owner: 'Ega (owner)', support: "Qo'llab-quvvatlash", readonly: "Faqat ko'rish" }
export const SEVERITY_LABEL: Record<string, string> = { critical: 'Jiddiy', warn: 'Ogohlantirish', info: "Ma'lumot" }

/** Alert rule codes of the vendor alert engine in plain Uzbek. */
export const RULE_LABEL: Record<string, string> = {
  device_silent_4h: 'Kassa 4 soatdan beri jim',
  device_silent_24h: 'Kassa 24 soatdan beri jim',
  shop_silent_72h: "Do'kon 72 soatdan beri jim",
  sync_backlog: 'Sinxron navbati to‘planib qoldi',
  sync_failed: 'Sinxron xatolari',
  sync_rejected_spike: 'Server ko‘p hodisani rad etdi',
  db_quick_check_failed: 'Kassa bazasi tekshiruvi xato',
  backup_stale: 'Kassa zaxirasi eski',
  server_backup_stale: 'Server zaxirasi eski',
  sales_drop_day: 'Kunlik savdo keskin tushdi',
  usage_drop: 'Foydalanish kamaydi',
  trial_ending: 'Sinov muddati tugayapti',
  license_expiring: 'Litsenziya tugayapti',
  crash_loop: 'Dastur qayta-qayta yiqilmoqda',
  orphan_shop: "Mijozga bog'lanmagan do'kon",
  printer_error: 'Printer xatosi',
  disk_low: 'Diskda joy kam',
  clock_skew: 'Kassa soati noto‘g‘ri',
}

export const MODULE_LABEL: Record<string, string> = {
  pack_units: 'Blok / dona', weighed: 'Tarozi (vazn)', marking: 'Markirovka (Asl belgisi)', nasiya: 'Nasiya',
  suppliers_debt: "Ta'minotchi qarzi", reorder: 'Buyurtma tavsiyasi', price_tags: 'Narx yorliqlari', expiry: 'Yaroqlilik muddati',
  variants: 'Variantlar (rang / o‘lcham)', exchange: 'Almashtirish', seasonal_discounts: 'Mavsumiy chegirmalar',
  wholesale: 'Ulgurji narx', delivery: 'Yetkazib berish', tables: 'Stollar', kitchen: 'Oshxona ekrani',
  modifiers: "Qo'shimchalar", recipes: 'Retseptlar', waiter: 'Ofitsiant', serials: 'Seriya raqamlari',
}

export const BUSINESS_LABEL: Record<string, string> = {
  grocery: "Oziq-ovqat do'koni", cafe: 'Kafe', fastfood: 'Fast-food', clothing: 'Kiyim', building: "Qurilish mollari",
}

const nf = new Intl.NumberFormat('ru-RU')

/** 1234567 -> "1 234 567 so'm" (narrow no-break spaces normalised to plain spaces). */
export function uzs(n: number | null | undefined): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return '—'
  return nf.format(Math.round(n)).replace(/\s/g, ' ') + " so'm"
}

export function num(n: number | null | undefined): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return '—'
  return nf.format(n).replace(/\s/g, ' ')
}

/** Seconds since an ISO time (null when missing / invalid). */
export function ageSeconds(iso: string | null | undefined, now: number = Date.now()): number | null {
  if (!iso) return null
  const t = Date.parse(iso)
  if (!Number.isFinite(t)) return null
  return Math.max(0, Math.round((now - t) / 1000))
}

/** "hozirgina", "5 daqiqa oldin", "3 soat oldin", "2 kun oldin", or "hech qachon". */
export function ago(iso: string | null | undefined, now: number = Date.now()): string {
  const s = ageSeconds(iso, now)
  if (s === null) return 'hech qachon'
  if (s < 60) return 'hozirgina'
  if (s < 3600) return `${Math.floor(s / 60)} daqiqa oldin`
  if (s < 86400) return `${Math.floor(s / 3600)} soat oldin`
  return `${Math.floor(s / 86400)} kun oldin`
}

/** "28.12.2026 14:05" in Tashkent time. */
export function dt(iso: string | null | undefined): string {
  if (!iso) return '—'
  const t = Date.parse(iso)
  if (!Number.isFinite(t)) return '—'
  const d = new Date(t + 5 * 3600 * 1000) // Asia/Tashkent, UTC+5, no DST
  const p = (n: number) => String(n).padStart(2, '0')
  return `${p(d.getUTCDate())}.${p(d.getUTCMonth() + 1)}.${d.getUTCFullYear()} ${p(d.getUTCHours())}:${p(d.getUTCMinutes())}`
}

export function bytes(n: number | null | undefined): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return '—'
  if (n >= 1 << 30) return `${(n / (1 << 30)).toFixed(1)} GB`
  if (n >= 1 << 20) return `${(n / (1 << 20)).toFixed(0)} MB`
  return `${Math.round(n / 1024)} KB`
}

export type Health = 'ok' | 'warn' | 'bad' | 'none'

/** Device / shop silence: under 1 hour ok, under 24 hours warn, longer bad, never seen none. */
export function silence(iso: string | null | undefined, now: number = Date.now()): Health {
  const s = ageSeconds(iso, now)
  if (s === null) return 'none'
  if (s < 3600) return 'ok'
  if (s < 86400) return 'warn'
  return 'bad'
}

/** Masks a license key for display: "ABCD-****-****-WXYZ". */
export function maskKey(key: string, last4: string): string {
  if (!key) return last4 ? `••••-${last4}` : '—'
  const parts = key.split('-')
  if (parts.length < 3) return key
  return parts.map((p, i) => (i === 0 || i === parts.length - 1 ? p : '•'.repeat(p.length))).join('-')
}
