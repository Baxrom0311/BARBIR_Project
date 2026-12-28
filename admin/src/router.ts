import { createRouter, createWebHistory, type RouteRecordRaw, type Router, type RouterHistory } from 'vue-router'
import { loadMe, ready, can, session } from './lib/session'
import type { Role } from './lib/api'

export const routes: RouteRecordRaw[] = [
  { path: '/kirish', name: 'login', component: () => import('./pages/Login.vue'), meta: { public: true } },
  { path: '/', name: 'home', component: () => import('./pages/Home.vue') },
  { path: '/mijozlar', name: 'customers', component: () => import('./pages/Customers.vue') },
  { path: '/mijozlar/:shop', name: 'customer', component: () => import('./pages/CustomerCard.vue'), props: true },
  { path: '/ogohlantirishlar', name: 'alerts', component: () => import('./pages/Alerts.vue') },
  { path: '/qurilmalar', name: 'fleet', component: () => import('./pages/Fleet.vue') },
  { path: '/obunalar', name: 'billing', component: () => import('./pages/Billing.vue') },
  { path: '/audit', name: 'audit', component: () => import('./pages/Audit.vue') },
  { path: '/adminlar', name: 'admins', component: () => import('./pages/Admins.vue'), meta: { role: 'owner' } },
  { path: '/:pathMatch(.*)*', redirect: '/' },
]

/** Builds the router with the sign-in guard: every page but /kirish needs a session (and TOTP when required). */
export function makeRouter(history: RouterHistory = createWebHistory('/admin/')): Router {
  const router = createRouter({ history, routes, scrollBehavior: () => ({ top: 0 }) })
  router.beforeEach(async (to) => {
    if (!session.checked) {
      try { await loadMe() } catch { /* network: treated as signed out, the login page shows the error */ }
    }
    if (to.meta.public) return true
    if (!ready()) return { name: 'login', query: to.fullPath !== '/' ? { next: to.fullPath } : {} }
    const role = to.meta.role as Role | undefined
    if (role && !can(role)) return { name: 'home' }
    return true
  })
  return router
}
