import { reactive } from 'vue'
import { api, ApiError, type AdminMe, type Role } from './api'

// The signed-in admin (null = not signed in). The cookie itself is httpOnly: the only way to know whether a
// session exists is to ask /auth/me.
export const session = reactive<{ me: AdminMe | null; checked: boolean }>({ me: null, checked: false })

export async function loadMe(): Promise<AdminMe | null> {
  try {
    session.me = await api.me()
  } catch (e) {
    if (!(e instanceof ApiError) || e.status !== 401) throw e
    session.me = null
  } finally {
    session.checked = true
  }
  return session.me
}

export function setMe(me: AdminMe | null) {
  session.me = me
  session.checked = true
}

/** True when the panel may be used (signed in, and TOTP enrolled when the server requires it). */
export function ready(me: AdminMe | null = session.me): boolean {
  return !!me && (me.totp_enabled || !me.totp_required)
}

const rank: Record<Role, number> = { readonly: 1, support: 2, owner: 3 }

/** Whether the signed-in admin has at least the given role. */
export function can(role: Role, me: AdminMe | null = session.me): boolean {
  return !!me && rank[me.role] >= rank[role]
}
