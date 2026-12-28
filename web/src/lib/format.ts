// Number / money / stock / date formatting for the owner back-office. Money is an integer number of so‘m, stock an
// integer number of base units (dona, or thousandths of a kg / litr / metr for measured goods), exactly as stored on
// the kassas and the server. Digits are grouped with a no-break space so a number never wraps.

export const NBSP = ' '

/** 1234567 -> "1 234 567" (no-break spaces); negatives keep a real minus sign. */
export function formatNum(n: number | null | undefined): string {
  if (n == null || !Number.isFinite(n)) return '—'
  const neg = n < 0
  const s = Math.round(Math.abs(n)).toString().replace(/\B(?=(\d{3})+(?!\d))/g, NBSP)
  return (neg ? '−' : '') + s
}

/** 12500 -> "12 500 so‘m". */
export function formatSom(n: number | null | undefined): string {
  if (n == null || !Number.isFinite(n)) return '—'
  return `${formatNum(n)}${NBSP}so‘m`
}

/** Signed delta: +3 / −2 / 0. */
export function formatDelta(n: number): string {
  if (n > 0) return '+' + formatNum(n)
  return formatNum(n)
}

/** Parses a typed money / quantity value ("12 500", "12500 so‘m") into an integer, or null when empty / invalid. */
export function parseIntInput(raw: unknown): number | null {
  if (typeof raw === 'number') return Number.isFinite(raw) ? Math.trunc(raw) : null
  if (typeof raw !== 'string') return null
  const s = raw.replace(/[\s ]/g, '').replace(/so[‘'`ʻ]?m$/i, '')
  if (!/^-?\d{1,15}$/.test(s)) return null
  return parseInt(s, 10)
}

export const UNIT_LABEL: Record<string, string> = { dona: 'dona', kg: 'kg', litr: 'litr', metr: 'metr' }

export function isMeasured(unit: string | undefined): boolean {
  return unit === 'kg' || unit === 'litr' || unit === 'metr'
}

/** Thousandths -> "1,25" (Uzbek decimal comma, at most 3 decimals, trailing zeros dropped). */
export function formatMilli(n: number): string {
  const neg = n < 0
  const a = Math.abs(Math.round(n))
  const whole = Math.floor(a / 1000)
  const frac = (a % 1000).toString().padStart(3, '0').replace(/0+$/, '')
  return (neg ? '−' : '') + formatNum(whole) + (frac ? ',' + frac : '')
}

/**
 * Stock / quantity in base units as the desktop shows it: "6 blok + 2 dona" with the total "Jami: 38 dona";
 * measured goods "1,25 kg". packQty 1 (or measured) gives just the total.
 */
export function formatStock(base: number, packQty: number, unit = 'dona'): { main: string; total: string } {
  if (isMeasured(unit)) {
    const v = `${formatMilli(base)}${NBSP}${UNIT_LABEL[unit] ?? unit}`
    return { main: v, total: v }
  }
  const total = `Jami: ${formatNum(base)}${NBSP}dona`
  const pq = Math.max(1, Math.trunc(packQty || 1))
  if (pq <= 1 || base === 0) return { main: `${formatNum(base)}${NBSP}dona`, total }
  const neg = base < 0
  const a = Math.abs(base)
  const blocks = Math.floor(a / pq)
  const units = a % pq
  const sign = neg ? '−' : ''
  let main: string
  if (blocks === 0) main = `${sign}${formatNum(units)}${NBSP}dona`
  else if (units === 0) main = `${sign}${formatNum(blocks)}${NBSP}blok`
  else main = `${sign}${formatNum(blocks)}${NBSP}blok + ${formatNum(units)}${NBSP}dona`
  return { main, total }
}

/** A quantity in base units in one short string ("8 dona", "1,5 kg"). */
export function formatQty(base: number, unit = 'dona'): string {
  if (isMeasured(unit)) return `${formatMilli(base)}${NBSP}${UNIT_LABEL[unit] ?? unit}`
  return `${formatNum(base)}${NBSP}dona`
}

const TZ_OFFSET_MS = 5 * 60 * 60 * 1000 // Asia/Tashkent, no DST

function tashkentParts(iso: string | null | undefined) {
  const ts = iso ? Date.parse(iso) : NaN
  if (!Number.isFinite(ts)) return null
  const d = new Date(ts + TZ_OFFSET_MS)
  const p = (n: number) => n.toString().padStart(2, '0')
  return { date: `${p(d.getUTCDate())}.${p(d.getUTCMonth() + 1)}.${d.getUTCFullYear()}`, time: `${p(d.getUTCHours())}:${p(d.getUTCMinutes())}` }
}

/** "28.12.2026" in Tashkent time. */
export function formatDate(iso: string | null | undefined): string {
  return tashkentParts(iso)?.date ?? '—'
}

/** "28.12.2026 14:05" in Tashkent time. */
export function formatDateTime(iso: string | null | undefined): string {
  const p = tashkentParts(iso)
  return p ? `${p.date} ${p.time}` : '—'
}

/** "YYYY-MM-DD" -> "28.12" (chart labels). */
export function formatDayShort(day: string): string {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(day)
  return m ? `${m[3]}.${m[2]}` : day
}

/** Today in Tashkent as YYYY-MM-DD (for date inputs). */
export function tashkentToday(now = Date.now()): string {
  return new Date(now + TZ_OFFSET_MS).toISOString().slice(0, 10)
}

export const PAYMENT_LABEL: Record<string, string> = { cash: 'Naqd', card: 'Karta', debt: 'Nasiya', mixed: 'Aralash', split: 'Aralash' }

export function paymentLabel(method: string): string {
  return PAYMENT_LABEL[method] ?? (method || '—')
}

export const ROLE_LABEL: Record<string, string> = { egasi: 'Egasi', kassir: 'Kassir', omborchi: 'Omborchi' }
