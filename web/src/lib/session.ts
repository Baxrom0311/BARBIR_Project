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
