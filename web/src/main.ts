import { ViteSSG } from 'vite-ssg'
import App from './App.vue'
import './style.css'

export const createApp = ViteSSG(
  App,
  {
    routes: [
      { path: '/', component: () => import('./pages/Home.vue') },
      { path: '/kirish', component: () => import('./pages/Login.vue') },
      { path: '/royxat', component: () => import('./pages/Register.vue') },
      { path: '/shartlar', component: () => import('./pages/Legal.vue'), props: { slug: 'shartlar' } },
      { path: '/maxfiylik', component: () => import('./pages/Legal.vue'), props: { slug: 'maxfiylik' } },
      // Onboarding wizard: outside the cabinet shell (the shell redirects here, so it must not render the shell).
      { path: '/kabinet/boshlash', component: () => import('./pages/kabinet/Boshlash.vue') },
      {
        path: '/kabinet',
        component: () => import('./pages/kabinet/Shell.vue'),
        // Detail pages take ?id= (not a path parameter): every cabinet URL is a prerendered static page.
        children: [
          { path: '', component: () => import('./pages/kabinet/Dashboard.vue') },
          { path: 'savdo', component: () => import('./pages/kabinet/Sales.vue') },
          { path: 'chek', component: () => import('./pages/kabinet/SaleDetail.vue') },
          { path: 'tovarlar', component: () => import('./pages/kabinet/Products.vue') },
          { path: 'tovar', component: () => import('./pages/kabinet/ProductEdit.vue') },
          { path: 'ombor', component: () => import('./pages/kabinet/Warehouse.vue') },
          { path: 'hamkorlar', component: () => import('./pages/kabinet/Partners.vue') },
          { path: 'hamkor', component: () => import('./pages/kabinet/PartyDetail.vue') },
          { path: 'smenalar', component: () => import('./pages/kabinet/Shifts.vue') },
          { path: 'smena', component: () => import('./pages/kabinet/ShiftDetail.vue') },
          { path: 'xodimlar', component: () => import('./pages/kabinet/Staff.vue') },
          { path: 'hisobotlar', component: () => import('./pages/kabinet/Reports.vue') },
          { path: 'qurilmalar', component: () => import('./pages/kabinet/Devices.vue') },
          { path: 'sozlamalar', component: () => import('./pages/kabinet/Settings.vue') },
          { path: 'obuna', component: () => import('./pages/kabinet/Subscription.vue') },
          { path: 'dokonlar', component: () => import('./pages/Cabinet.vue') },
        ],
      },
      { path: '/ulash', component: () => import('./pages/Ulash.vue') },
      { path: '/yuklab-olish', component: () => import('./pages/YuklabOlish.vue') },
      { path: '/:pathMatch(.*)*', component: () => import('./pages/NotFound.vue') },
    ],
    scrollBehavior(to, _from, saved) {
      if (saved) return saved
      if (to.hash) return { el: to.hash, behavior: 'smooth' }
      return { top: 0 }
    },
  },
  () => {},
)
