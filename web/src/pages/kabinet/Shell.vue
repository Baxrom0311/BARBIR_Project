<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useHead } from '@unhead/vue'
import { api } from '../../lib/api'
import { session } from '../../lib/session'
import { bo, currentShop, loadShell, selectShop, shell } from '../../lib/backoffice'
import { formatUzPhone } from '../../lib/validation'
import { markRedirected, shouldOnboard } from '../../lib/onboarding'

// App shell of the owner cabinet: shop switcher + menu (sidebar on wide screens, drawer on phones). Every child page
// works on shell.shopId and is re-created when the shop changes.
useHead({ title: 'Kabinet — Bari Biz!', meta: [{ name: 'robots', content: 'noindex' }] })
const route = useRoute()
const router = useRouter()
const open = ref(false)

interface MenuItem { to: string; label: string; icon: string }
const menu: MenuItem[] = [
  { to: '/kabinet', label: 'Bosh sahifa', icon: 'M3 11l9-7 9 7v9a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z' },
  { to: '/kabinet/savdo', label: 'Savdo (cheklar)', icon: 'M6 3h12v18l-3-2-3 2-3-2-3 2zM9 8h6M9 12h6' },
  { to: '/kabinet/tovarlar', label: 'Tovarlar', icon: 'M4 7l8-4 8 4v10l-8 4-8-4zM4 7l8 4 8-4M12 11v10' },
  { to: '/kabinet/ombor', label: 'Ombor', icon: 'M3 21V8l9-5 9 5v13M7 21v-8h10v8' },
  { to: '/kabinet/hamkorlar', label: 'Hamkorlar', icon: 'M8 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM2 21a6 6 0 0 1 12 0M16 11a3 3 0 1 0 0-6M22 21a5 5 0 0 0-6-4.9' },
  { to: '/kabinet/smenalar', label: 'Smenalar', icon: 'M12 7v5l3 2M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0z' },
  { to: '/kabinet/xodimlar', label: 'Xodimlar', icon: 'M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM4 21a8 8 0 0 1 16 0' },
  { to: '/kabinet/hisobotlar', label: 'Hisobotlar', icon: 'M4 20V10M10 20V4M16 20v-7M22 20H2' },
  { to: '/kabinet/qurilmalar', label: 'Qurilmalar', icon: 'M3 5h18v11H3zM8 21h8M12 16v5' },
  { to: '/kabinet/sozlamalar', label: 'Sozlamalar', icon: 'M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM19 12a7 7 0 0 0-.1-1.2l2-1.6-2-3.4-2.4 1a7 7 0 0 0-2-1.2L14 3h-4l-.5 2.6a7 7 0 0 0-2 1.2l-2.4-1-2 3.4 2 1.6A7 7 0 0 0 5 12c0 .4 0 .8.1 1.2l-2 1.6 2 3.4 2.4-1c.6.5 1.3.9 2 1.2L10 21h4l.5-2.6c.7-.3 1.4-.7 2-1.2l2.4 1 2-3.4-2-1.6c.1-.4.1-.8.1-1.2z' },
  { to: '/kabinet/obuna', label: 'Obuna', icon: 'M3 7h18v10H3zM3 11h18' },
  { to: '/kabinet/dokonlar', label: 'Do‘konlarim', icon: 'M4 9l1-5h14l1 5M4 9v11h16V9M4 9h16M9 20v-6h6v6' },
]

const shop = computed(() => currentShop())
const freePage = computed(() => route.path.startsWith('/kabinet/dokonlar'))

// detail pages light up their list's menu item
const PARENT: Record<string, string> = { '/kabinet/chek': '/kabinet/savdo', '/kabinet/tovar': '/kabinet/tovarlar', '/kabinet/hamkor': '/kabinet/hamkorlar', '/kabinet/smena': '/kabinet/smenalar' }
function isActive(to: string): boolean {
  const path = route.path.length > 1 && route.path.endsWith('/') ? route.path.slice(0, -1) : route.path
  return (PARENT[path] ?? path) === to
}

async function logout() {
  try { await api.logout() } catch { /* cookie may already be gone */ }
  session.status = 'out'
  shell.status = 'loading'
  shell.me = null
  router.push('/kirish')
}

function onShopChange(ev: Event) {
  selectShop((ev.target as HTMLSelectElement).value)
}

watch(() => shell.status, (s) => {
  if (s === 'out') {
    session.status = 'out'
    router.replace('/kirish')
  } else if (s === 'ready') {
    session.status = 'in'
  }
})
watch(() => route.fullPath, () => { open.value = false })

// A new, unconfigured shop goes through the onboarding wizard first (rule and loop guards: lib/onboarding.ts).
// Do'konlarim stays reachable so the owner can always manage shops.
// Banner + menu entry while the shop has no business type/modules saved (independent of the one-time redirect).
const setupNeeded = ref(false)
async function refreshSetupNeeded() {
  const s = currentShop()
  setupNeeded.value = false
  // A linked kassa means the shop is already set up (same rule as the redirect): no check at all.
  if (shell.status !== 'ready' || !s || (s.devices?.active ?? 0) > 0) return
  try {
    const m = await bo(s.shop_id).modules()
    if (currentShop()?.shop_id === s.shop_id) setupNeeded.value = m.configured === false
  } catch { /* unknown: no banner */ }
}
const setupLink = computed(() => ({ path: '/kabinet/boshlash', query: { shop: shell.shopId } }))

let checking = ''
async function maybeOnboard() {
  const s = currentShop()
  if (shell.status !== 'ready' || !s || freePage.value || checking === s.shop_id) return
  checking = s.shop_id
  try {
    if (await shouldOnboard(s) && shell.shopId === s.shop_id && !freePage.value) {
      markRedirected(s.shop_id)
      await router.replace({ path: '/kabinet/boshlash', query: { shop: s.shop_id } })
    }
  } finally {
    checking = ''
  }
}
watch(() => [shell.status, shell.shopId] as const, () => { void maybeOnboard(); void refreshSetupNeeded() }, { immediate: true })
onMounted(() => { loadShell() })
</script>
<template>
  <div class="mx-auto w-full max-w-7xl lg:grid lg:grid-cols-[248px_1fr] lg:gap-6 lg:px-6">
    <!-- phone top bar -->
    <div class="sticky top-16 z-30 flex items-center gap-2 border-b border-line bg-canvas/95 px-4 py-2 backdrop-blur lg:hidden">
      <button type="button" class="grid h-11 w-11 place-items-center rounded-xl border border-line bg-card" :aria-expanded="open" aria-controls="bo-nav" aria-label="Kabinet menyusi" data-test="menu-toggle" @click="open = !open">
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path v-if="!open" d="M4 7h16M4 12h16M4 17h16"/><path v-else d="M6 6l12 12M18 6L6 18"/></svg>
      </button>
      <p class="min-w-0 flex-1 truncate font-extrabold">{{ shop?.store_name ?? 'Kabinet' }}</p>
    </div>

    <aside id="bo-nav" :class="open ? 'block' : 'hidden'" class="border-b border-line bg-card px-4 pb-4 lg:sticky lg:top-20 lg:block lg:h-[calc(100vh-6rem)] lg:overflow-y-auto lg:rounded-2xl lg:border lg:py-4" aria-label="Kabinet">
      <div v-if="shell.me" class="pt-3 lg:pt-0">
        <label v-if="shell.me.shops.length > 1" for="bo-shop" class="label">Do‘kon</label>
        <select v-if="shell.me.shops.length > 1" id="bo-shop" class="field" :value="shell.shopId" data-test="shop-switch" @change="onShopChange">
          <option v-for="s in shell.me.shops" :key="s.shop_id" :value="s.shop_id">{{ s.store_name }}</option>
        </select>
        <p v-else-if="shop" class="break-words text-lg font-extrabold">{{ shop.store_name }}</p>
        <p class="num mt-1 text-sm text-mute">{{ formatUzPhone(shell.me.phone) }}</p>
      </div>
      <nav class="mt-3 flex flex-col gap-0.5">
        <RouterLink v-if="setupNeeded" :to="setupLink" class="flex min-h-[44px] items-center gap-3 rounded-xl bg-brand px-3 text-[15px] font-bold text-[#04130d]" data-test="menu-setup">
          <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12.5l4.5 4.5L19 7"/></svg>
          Sozlashni yakunlash
        </RouterLink>
        <RouterLink
          v-for="m in menu" :key="m.to" :to="m.to"
          class="flex min-h-[44px] items-center gap-3 rounded-xl px-3 text-[15px] font-semibold"
          :class="isActive(m.to) ? 'bg-brand-soft text-brand-ink' : 'text-ink hover:bg-line/50'"
          :aria-current="isActive(m.to) ? 'page' : undefined"
        >
          <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path :d="m.icon" /></svg>
          {{ m.label }}
        </RouterLink>
      </nav>
      <button type="button" class="btn btn-ghost btn-sm mt-4 w-full" @click="logout">Chiqish</button>
    </aside>

    <section class="min-w-0 px-4 py-5 lg:px-0 lg:py-6">
      <div v-if="shell.status === 'loading'" class="space-y-3" role="status" aria-label="Yuklanmoqda">
        <div class="h-10 w-1/2 animate-pulse rounded-xl bg-line/60" />
        <div class="h-32 animate-pulse rounded-2xl bg-line/60" />
      </div>
      <div v-else-if="shell.status === 'error'" class="rounded-2xl border border-line bg-card p-6">
        <p class="font-semibold text-danger" role="alert">Ma’lumotni yuklab bo‘lmadi. Internetga ulanishni tekshiring.</p>
        <button type="button" class="btn btn-primary btn-sm mt-4" @click="loadShell()">Qayta urinish</button>
      </div>
      <template v-else-if="shell.status === 'ready'">
        <div v-if="setupNeeded && !freePage" class="mb-5 flex flex-col gap-3 rounded-2xl border border-brand bg-brand-soft p-4 sm:flex-row sm:items-center sm:justify-between" data-test="setup-banner">
          <div>
            <p class="font-extrabold text-brand-ink">Do‘konni sozlashni yakunlang</p>
            <p class="mt-1 text-sm text-ink">Biznes turini va kerakli modullarni tanlang: kassa va kabinet shunga moslashadi.</p>
          </div>
          <RouterLink :to="setupLink" class="btn btn-primary btn-sm shrink-0">Sozlashni boshlash</RouterLink>
        </div>
        <RouterView v-if="shell.shopId || freePage" :key="shell.shopId" />
        <div v-else class="rounded-2xl border border-dashed border-line bg-card p-8 text-center">
          <p class="text-xl font-extrabold">Hali do‘kon yo‘q</p>
          <p class="mx-auto mt-2 max-w-md text-mute">Birinchi do‘koningizni qo‘shing, so‘ng kassa dasturini ulang.</p>
          <RouterLink to="/kabinet/dokonlar" class="btn btn-primary btn-sm mt-4">Do‘kon qo‘shish</RouterLink>
        </div>
      </template>
    </section>
  </div>
</template>
