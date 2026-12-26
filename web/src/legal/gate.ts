import { LEGAL_VERSION, OPERATOR, OPTIONAL_PARAMS, PARAMS, type Operator } from './operator'

export const REQUIRED_OPERATOR_FIELDS = ['name', 'inn', 'address', 'email'] as const

export function missingFields(op: Operator = OPERATOR, params: Record<string, string> = PARAMS): string[] {
  const out: string[] = []
  for (const k of REQUIRED_OPERATOR_FIELDS) if (!op[k].trim()) out.push(k)
  if (op.legalForm === 'other' && !op.legalFormLabel.trim()) out.push('legalFormLabel')
  for (const [k, v] of Object.entries(params)) if (!OPTIONAL_PARAMS.includes(k) && !v.trim()) out.push(k)
  return out
}

/** The one switch deciding whether the legal documents are shown. */
export function isPublishable(op: Operator = OPERATOR, params: Record<string, string> = PARAMS, version: string = LEGAL_VERSION): boolean {
  return op.ready === true && missingFields(op, params).length === 0 && /^\d{4}-\d{2}-\d{2}/.test(version) && !/draft/i.test(version)
}
