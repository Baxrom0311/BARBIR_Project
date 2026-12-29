<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useRoute } from 'vue-router'
import { uz } from './i18n/uz'
import { CONTACT } from './config'
import { checkSession, session } from './lib/session'

const t = uz
const dark = ref(false)
const open = ref(false)
const hasContact = Object.values(CONTACT).some(Boolean)
const route = useRoute()
// The owner cabinet is an app: no marketing footer under it.
const inCabinet = computed(() => route.path.startsWith('/kabinet'))

onMounted(() => {
  dark.value = document.documentElement.getAttribute('data-theme') === 'dark'
  if (session.status === 'unknown') checkSession()
})
function toggle() {
  dark.value = !dark.value
  const v = dark.value ? 'dark' : 'light'
  document.documentElement.setAttribute('data-theme', v)
  try { localStorage.setItem('theme', v) } catch { /* ignore */ }
}
</script>

<template>
  <a href="#main" class="sr-only focus:not-sr-only focus:fixed focus:left-4 focus:top-4 focus:z-[60] focus:rounded-lg focus:bg-brand focus:px-4 focus:py-2 focus:font-bold focus:text-[#04130d]">{{ t.nav.skip }}</a>
  <header class="print:hidden sticky top-0 z-50 border-b border-line bg-canvas/90 backdrop-blur">
    <div class="wrap flex h-16 items-center gap-3">
      <RouterLink :to="inCabinet ? '/kabinet' : '/'" class="flex items-center gap-2 whitespace-nowrap text-lg font-extrabold tracking-tight" :aria-label="inCabinet ? 'Bari Biz! — kabinet' : 'Bari Biz! — bosh sahifa'">
        <svg width="32" height="32" viewBox="0 0 32 32" aria-hidden="true"><rect width="32" height="32" rx="8" fill="#09090B"/><path d="M9 8h7.5a4.5 4.5 0 0 1 2 8.5A4.8 4.8 0 0 1 17.5 26H9z" fill="none" stroke="#10B981" stroke-width="3" stroke-linejoin="round"/><circle cx="24" cy="23" r="2.2" fill="#10B981"/></svg>
        {{ t.brand }}
      </RouterLink>
      <span v-if="inCabinet" class="ml-1 rounded-full bg-brand-soft px-2.5 py-0.5 text-xs font-bold text-brand-ink">Kabinet</span>
      <nav v-if="!inCabinet" class="ml-6 hidden items-center gap-1 md:flex" aria-label="Asosiy">
        <RouterLink v-for="n in t.nav.items" :key="n.href" :to="'/' + n.href" class="rounded-lg px-3 py-2 text-[15px] font-semibold text-mute hover:text-ink">{{ n.label }}</RouterLink>
      </nav>
      <div class="ml-auto flex items-center gap-2">
        <button type="button" class="grid h-11 w-11 place-items-center rounded-xl border border-line bg-card text-ink" :aria-label="dark ? t.nav.themeLight : t.nav.themeDark" @click="toggle">
          <svg v-if="dark" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/></svg>
          <svg v-else width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z"/></svg>
        </button>
        <RouterLink v-if="inCabinet" to="/" class="btn btn-ghost hidden !px-4 sm:inline-flex">Saytga qaytish</RouterLink>
        <RouterLink v-else-if="session.status === 'in'" to="/kabinet" class="btn btn-primary !px-4">{{ t.auth.meta.cabinet }}</RouterLink>
        <template v-else>
          <RouterLink to="/kirish" class="btn btn-ghost hidden sm:inline-flex">{{ t.nav.login }}</RouterLink>
          <RouterLink to="/royxat" class="btn btn-primary hidden !px-4 min-[430px]:inline-flex">{{ t.nav.start }}</RouterLink>
        </template>
        <button v-if="!inCabinet" type="button" class="grid h-11 w-11 place-items-center rounded-xl border border-line bg-card md:hidden" :aria-expanded="open" aria-controls="mnav" :aria-label="t.nav.menu" @click="open = !open">
          <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path v-if="!open" d="M4 7h16M4 12h16M4 17h16"/><path v-else d="M6 6l12 12M18 6L6 18"/></svg>
        </button>
      </div>
    </div>
    <nav v-show="open && !inCabinet" id="mnav" class="wrap border-t border-line pb-3 md:hidden" aria-label="Mobil menyu">
      <RouterLink v-for="n in t.nav.items" :key="n.href" :to="'/' + n.href" class="block rounded-lg px-2 py-3 text-base font-semibold" @click="open = false">{{ n.label }}</RouterLink>
      <RouterLink v-if="session.status === 'in'" to="/kabinet" class="btn btn-primary mt-2 w-full" @click="open = false">{{ t.auth.meta.cabinet }}</RouterLink>
      <template v-else>
        <RouterLink to="/kirish" class="block rounded-lg px-2 py-3 text-base font-semibold" @click="open = false">{{ t.nav.login }}</RouterLink>
        <RouterLink to="/royxat" class="btn btn-primary mt-2 w-full" @click="open = false">{{ t.nav.start }}</RouterLink>
      </template>
    </nav>
  </header>

  <main id="main"><RouterView /></main>

  <footer v-if="!inCabinet" class="print:hidden border-t border-line">
    <div class="wrap flex flex-col gap-6 py-10 sm:flex-row sm:items-start sm:justify-between">
      <div>
        <p class="text-lg font-extrabold">{{ t.brand }}</p>
        <p class="mt-1 text-sm text-mute">© {{ new Date().getFullYear() }} {{ t.brand }}. {{ t.footer.rights }}</p>
        <nav class="mt-3 flex flex-col gap-1 text-sm" :aria-label="t.footer.legalNav">
          <RouterLink to="/shartlar" class="inline-flex min-h-[44px] items-center font-semibold underline">{{ t.footer.terms }}</RouterLink>
          <RouterLink to="/maxfiylik" class="inline-flex min-h-[44px] items-center font-semibold underline">{{ t.footer.privacy }}</RouterLink>
        </nav>
      </div>
      <div v-if="hasContact" class="text-sm">
        <p class="font-bold">{{ t.footer.contactTitle }}</p>
        <ul class="mt-2 space-y-1 text-mute">
          <li v-if="CONTACT.phone">{{ t.footer.phone }}: <a class="underline" :href="'tel:' + CONTACT.phone">{{ CONTACT.phone }}</a></li>
          <li v-if="CONTACT.telegram">{{ t.footer.telegram }}: <a class="underline" :href="'https://t.me/' + CONTACT.telegram.replace('@', '')">{{ CONTACT.telegram }}</a></li>
          <li v-if="CONTACT.email">{{ t.footer.email }}: <a class="underline" :href="'mailto:' + CONTACT.email">{{ CONTACT.email }}</a></li>
        </ul>
      </div>
    </div>
  </footer>
</template>
