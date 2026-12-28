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
      { path: '/kabinet', component: () => import('./pages/Cabinet.vue') },
      { path: '/ulash', component: () => import('./pages/Ulash.vue') },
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
