import { uz } from '../i18n/uz'
import type { LicenseInfo } from './api'

export type Tone = 'good' | 'warn' | 'bad' | 'mute'

export function licenseBadge(l: LicenseInfo): { text: string; tone: Tone } {
  const t = uz.cabinet.license
  switch (l.state) {
    case 'trial': return { text: t.trial(l.days_left), tone: l.days_left != null && l.days_left <= 3 ? 'warn' : 'good' }
    case 'active': return { text: t.active, tone: 'good' }
    case 'expired': return { text: t.expired, tone: 'bad' }
    case 'revoked': return { text: t.revoked, tone: 'bad' }
    default: return { text: t.unknown, tone: 'mute' }
  }
}

export function relativeTime(iso: string | null | undefined, now = Date.now()): string {
  const r = uz.cabinet.rel
  const ts = iso ? Date.parse(iso) : NaN
  if (!Number.isFinite(ts)) return r.never
  const s = Math.max(0, Math.floor((now - ts) / 1000))
  if (s < 60) return r.now
  if (s < 3600) return r.min(Math.floor(s / 60))
  if (s < 86400) return r.hour(Math.floor(s / 3600))
  return r.day(Math.floor(s / 86400))
}
