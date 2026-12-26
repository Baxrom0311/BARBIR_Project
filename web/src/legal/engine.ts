import { OPTIONAL_PARAMS, type LegalForm, type Operator } from './operator'

export type Block =
  | { t: 'p'; x: string }
  | { t: 'ul'; x: string[] }
  | { t: 'table'; head: string[]; rows: string[][] }
export interface Section { title: string; blocks: Block[] }
export interface LegalDoc { slug: 'shartlar' | 'maxfiylik'; title: string; sections: Section[] }

export interface Inline { k: 't' | 'b' | 'a'; x: string; href?: string }
export type RBlock =
  | { t: 'p'; num?: string; seg: Inline[] }
  | { t: 'ul'; items: Inline[][] }
  | { t: 'table'; head: string[]; rows: Inline[][][] }
export interface RSection { id: string; n: number; title: string; blocks: RBlock[] }
export interface RDoc { slug: string; title: string; sections: RSection[]; unresolved: string[] }

const MONTHS = ['yanvar', 'fevral', 'mart', 'aprel', 'may', 'iyun', 'iyul', 'avgust', 'sentabr', 'oktabr', 'noyabr', 'dekabr']

export function formLabel(op: Operator): string {
  const m: Record<LegalForm, string> = {
    yatt: "Yakka tartibdagi tadbirkor",
    mchj: "Mas'uliyati cheklangan jamiyat",
    other: op.legalFormLabel.trim() || 'Tadbirkorlik subyekti',
  }
  return m[op.legalForm]
}

export function versionDate(version: string): string {
  const m = /^(\d{4})-(\d{2})-(\d{2})/.exec(version)
  if (!m) return ''
  const mi = Number(m[2]) - 1
  return MONTHS[mi] ? `${Number(m[3])} ${MONTHS[mi]} ${m[1]}` : ''
}

export function buildValues(op: Operator, params: Record<string, string>, version: string): Record<string, string> {
  const opt = (label: string, v: string) => (v.trim() ? `, ${label}: ${v.trim()}` : '')
  return {
    ...params,
    OPERATOR_NAME: op.name.trim(),
    INN: op.inn.trim(),
    HUQUQIY_SHAKL: formLabel(op),
    ADDRESS: op.address.trim(),
    EMAIL: op.email.trim(),
    MAXFIYLIK_EMAIL: op.email.trim(),
    TELEFON_Q: opt('telefon', op.phone),
    TELEGRAM_Q: opt('Telegram', op.telegram),
    SANA_Q: opt("ro'yxatdan o'tgan sana", op.registeredAt),
    BANK_Q: opt('bank rekvizitlari', op.bank),
    VERSIYA: version,
    SANA: versionDate(version),
  }
}

/** Removes lawyer/decision notes such as [YURIST TEKSHIRSIN: ...] and [QAROR: ...]. */
export function stripNotes(s: string): string {
  return s
    .replace(/\[(?:YURIST TEKSHIRSIN|QAROR|YANGILANADI)[^\]]*\]/g, '')
    .replace(/[ \t]{2,}/g, ' ')
    .replace(/\s+([.,;:])/g, '$1')
    .trim()
}

export function substitute(s: string, values: Record<string, string>): string {
  return s.replace(/\{\{([A-Z_]+)\}\}/g, (m, k: string) => {
    if (k in values && (values[k] || OPTIONAL_PARAMS.includes(k) || k.endsWith('_Q'))) return values[k] ?? ''
    return m
  })
}

/** Tiny safe inline parser: **bold** and [text](/internal-path). Never emits HTML. */
export function parseInline(s: string): Inline[] {
  const out: Inline[] = []
  const re = /\*\*(.+?)\*\*|\[([^\]]+)\]\((\/[a-z]*)\)/g
  let last = 0
  let m: RegExpExecArray | null
  while ((m = re.exec(s))) {
    if (m.index > last) out.push({ k: 't', x: s.slice(last, m.index) })
    if (m[1] !== undefined) out.push({ k: 'b', x: m[1] })
    else out.push({ k: 'a', x: m[2], href: m[3] })
    last = m.index + m[0].length
  }
  if (last < s.length) out.push({ k: 't', x: s.slice(last) })
  return out
}

const prep = (s: string, v: Record<string, string>) => stripNotes(substitute(stripNotes(s), v))

export function renderDoc(doc: LegalDoc, values: Record<string, string>): RDoc {
  const sections: RSection[] = doc.sections.map((sec, i) => {
    const blocks: RBlock[] = []
    for (const b of sec.blocks) {
      if (b.t === 'p') {
        const x = prep(b.x, values)
        if (!x) continue
        const m = /^(\d+\.\d+)\.\s+([\s\S]*)$/.exec(x)
        blocks.push(m ? { t: 'p', num: m[1], seg: parseInline(m[2]) } : { t: 'p', seg: parseInline(x) })
      } else if (b.t === 'ul') {
        const items = b.x.map((x) => prep(x, values)).filter(Boolean).map(parseInline)
        if (items.length) blocks.push({ t: 'ul', items })
      } else {
        blocks.push({ t: 'table', head: b.head.map((h) => prep(h, values)), rows: b.rows.map((r) => r.map((c) => parseInline(prep(c, values)))) })
      }
    }
    return { id: `b${i + 1}`, n: i + 1, title: prep(sec.title, values), blocks }
  })
  const text = JSON.stringify(sections)
  const unresolved = Array.from(new Set(text.match(/\{\{[^}]*\}\}/g) ?? []))
  return { slug: doc.slug, title: doc.title, sections, unresolved }
}
