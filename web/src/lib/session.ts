import { reactive } from 'vue'
import { api, ApiError } from './api'

/** Light client-only login state; the real session is an HttpOnly cookie. */
export const session = reactive({ status: 'unknown' as 'unknown' | 'in' | 'out' })

/** Silent check. Never throws; network errors leave status unchanged. */
export async function checkSession(): Promise<void> {
  try {
    await api.me()
    session.status = 'in'
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) session.status = 'out'
  }
}

/** Where to go after login / signup: only the kassa onboarding page may be requested (no open redirect). */
export function safeNext(q: unknown): string {
  const v = Array.isArray(q) ? q[0] : q
  if (typeof v === 'string' && /^\/ulash(\?code=[A-Za-z0-9 -]{0,12})?$/.test(v)) return v
  return '/kabinet'
}
