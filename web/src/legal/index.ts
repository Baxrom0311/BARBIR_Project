import { buildValues, renderDoc, type LegalDoc, type RDoc } from './engine'
import { isPublishable } from './gate'
import { LEGAL_VERSION, OPERATOR, PARAMS } from './operator'
import { MAXFIYLIK } from './maxfiylik'
import { SHARTLAR } from './shartlar'

export const DOCS: Record<'shartlar' | 'maxfiylik', LegalDoc> = { shartlar: SHARTLAR, maxfiylik: MAXFIYLIK }
export const legalLive = isPublishable()

/** Returns null unless the documents may be published. Never returns text with placeholders. */
export function getLegalDoc(slug: 'shartlar' | 'maxfiylik'): RDoc | null {
  if (!legalLive) return null
  const d = renderDoc(DOCS[slug], buildValues(OPERATOR, PARAMS, LEGAL_VERSION))
  return d.unresolved.length ? null : d
}
