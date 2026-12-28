import { createApp } from 'vue'
import App from './App.vue'
import { makeRouter } from './router'
import { setLoggedOutHandler } from './lib/api'
import { setMe } from './lib/session'
import './style.css'

// Theme: saved choice, else the system preference (no inline script: the server's CSP allows only 'self').
try {
  const t = localStorage.getItem('admin-theme')
  const dark = t === 'dark' || (t !== 'light' && matchMedia('(prefers-color-scheme: dark)').matches)
  if (dark) document.documentElement.setAttribute('data-theme', 'dark')
} catch { /* storage blocked */ }

const router = makeRouter()
setLoggedOutHandler(() => {
  setMe(null)
  if (router.currentRoute.value.name !== 'login') void router.push({ name: 'login' })
})
createApp(App).use(router).mount('#app')
