<script setup lang="ts">
import { computed, ref } from 'vue'
import { useRouter } from 'vue-router'
import { api } from '../lib/api'
import { can, session, setMe } from '../lib/session'
import { ROLE_LABEL } from '../lib/format'

const router = useRouter()
const menuOpen = ref(false)

const nav = computed(() => [
  { to: '/', label: 'Bosh sahifa', icon: '◎' },
  { to: '/mijozlar', label: 'Mijozlar', icon: '◫' },
  { to: '/ogohlantirishlar', label: 'Ogohlantirishlar', icon: '△' },
  { to: '/qurilmalar', label: 'Qurilmalar', icon: '▣' },
  { to: '/obunalar', label: 'Obunalar', icon: '¤' },
  { to: '/audit', label: 'Audit', icon: '≡' },
  ...(can('owner') ? [{ to: '/adminlar', label: 'Adminlar', icon: '◉' }] : []),
])

async function logout() {
  try { await api.logout() } catch { /* the cookie is cleared server side anyway */ }
  setMe(null)
  await router.push({ name: 'login' })
}

function toggleTheme() {
  const root = document.documentElement
  const dark = root.getAttribute('data-theme') !== 'dark'
  if (dark) root.setAttribute('data-theme', 'dark')
  else root.removeAttribute('data-theme')
  try { localStorage.setItem('admin-theme', dark ? 'dark' : 'light') } catch { /* storage blocked */ }
}
</script>

<template>
  <div class="min-h-screen lg:flex">
    <aside
      class="bg-night text-white lg:sticky lg:top-0 lg:flex lg:h-screen lg:w-[220px] lg:flex-col"
      aria-label="Asosiy menyu"
    >
      <div class="flex items-center justify-between px-4 py-3 lg:py-5">
        <RouterLink to="/" class="flex items-center gap-2 font-extrabold">
          <span class="grid h-8 w-8 place-items-center rounded-lg bg-brand text-black">B</span>
          <span>Bari Biz! <span class="text-brand">Admin</span></span>
        </RouterLink>
        <button class="btn btn-xs border border-white/20 lg:hidden" :aria-expanded="menuOpen" @click="menuOpen = !menuOpen">
          Menyu
        </button>
      </div>
      <nav :class="[menuOpen ? 'block' : 'hidden', 'px-2 pb-3 lg:block lg:flex-1']">
        <RouterLink
          v-for="n in nav"
          :key="n.to"
          :to="n.to"
          class="mb-1 flex min-h-[44px] items-center gap-3 rounded-xl px-3 text-sm font-semibold text-white/75 hover:bg-white/10 hover:text-white"
          :active-class="n.to === '/' ? 'is-home' : '!bg-brand !text-black'"
          exact-active-class="!bg-brand !text-black"
          @click="menuOpen = false"
        >
          <span aria-hidden="true" class="w-4 text-center">{{ n.icon }}</span>{{ n.label }}
        </RouterLink>
      </nav>
      <div :class="[menuOpen ? 'block' : 'hidden', 'border-t border-white/10 p-3 text-xs lg:block']">
        <div class="truncate font-semibold">{{ session.me?.name || session.me?.email }}</div>
        <div class="text-white/60">{{ ROLE_LABEL[session.me?.role ?? ''] }}</div>
        <div class="mt-2 flex gap-2">
          <button class="btn btn-xs border border-white/20" @click="toggleTheme">Tema</button>
          <button class="btn btn-xs border border-white/20" @click="logout">Chiqish</button>
        </div>
      </div>
    </aside>
    <main class="min-w-0 flex-1 px-4 py-5 sm:px-6 lg:px-8">
      <slot />
    </main>
  </div>
</template>
