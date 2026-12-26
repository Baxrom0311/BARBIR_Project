/** Mirrors mobile/lib/core/utils/formatters.dart (formatUzPhone / isValidUzPhone). */
export function formatUzPhone(raw: string): string {
  const digits = raw.replace(/[^0-9]/g, '')
  let local: string
  if (digits.startsWith('998')) local = digits.slice(3)
  else if (raw.trimStart().startsWith('+') && (digits === '9' || digits === '99')) local = ''
  else local = digits
  if (local.length > 9) local = local.slice(0, 9)
  if (!local) return '+998 '
  let out = '+998 '
  for (let i = 0; i < local.length; i++) {
    if (i === 2 || i === 5 || i === 7) out += ' '
    out += local[i]
  }
  return out
}

const PREFIXES = new Set(['20','33','50','55','70','77','88','90','91','93','94','95','97','98','99','61','62','65','66','67','69','71','72','73','74','75','76','78','79'])

export function isValidUzPhone(raw: string): boolean {
  const digits = formatUzPhone(raw).replace(/[^0-9]/g, '')
  if (digits.length !== 12 || !digits.startsWith('998')) return false
  const local = digits.slice(3)
  if (!PREFIXES.has(local.slice(0, 2))) return false
  if (local.slice(2) === '0000000') return false
  return true
}

/** Wire format sent to the server: +998XXXXXXXXX */
export function phoneToWire(raw: string): string {
  return '+' + formatUzPhone(raw).replace(/[^0-9]/g, '')
}

export const PASSWORD_MIN = 8
export const STORE_NAME_MAX = 80

export function isValidPassword(p: string): boolean {
  return p.length >= PASSWORD_MIN
}

/** 0 = too short, 1 = weak, 2 = fair, 3 = good */
export function passwordStrength(p: string): 0 | 1 | 2 | 3 {
  if (p.length < PASSWORD_MIN) return 0
  const classes = [/[a-z]/, /[A-Z]/, /[0-9]/, /[^A-Za-z0-9]/].filter((r) => r.test(p)).length
  if (p.length >= 12 && classes >= 3) return 3
  if (classes >= 3 || p.length >= 12) return 2
  return classes >= 2 ? 2 : 1
}
