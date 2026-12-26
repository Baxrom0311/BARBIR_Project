<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import { useHead } from '@unhead/vue'
import { uz } from '../i18n/uz'
import { api, ApiError, type Me } from '../lib/api'
import { session } from '../lib/session'
import { formatUzPhone, STORE_NAME_MAX } from '../lib/validation'
import ShopCard from '../components/ShopCard.vue'

const c = uz.cabinet
const router = useRouter()
useHead({ title: `${c.title} — ${uz.brand}`, meta: [{ name: 'robots', content: 'noindex' }] })

const me = ref<Me | null>(null)
const status = ref<'loading' | 'ready' | 'error'>('loading')
const adding = ref(false)
const newName = ref('')
const addBusy = ref(false)
const addErr = ref('')
const nameEl = ref<HTMLInputElement | null>(null)

function toLogin() {
  session.status = 'out'
  router.replace('/kirish')
}

async function load(silent = false) {
  if (!silent) status.value = 'loading'
  try {
    me.value = await api.me()
    session.status = 'in'
    status.value = 'ready'
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) return toLogin()
    if (!silent || !me.value) status.value = 'error'
  }
}

async function logout() {
  try { await api.logout() } catch { /* cookie may already be gone */ }
  session.status = 'out'
  router.push('/kirish')
}

async function openAdd() {
  adding.value = true
  addErr.value = ''
  await nextTick()
  nameEl.value?.focus()
}

async function addShop() {
  const name = newName.value.trim()
  if (!name || name.length > STORE_NAME_MAX) { addErr.value = name ? uz.auth.err.storeNameLong : uz.auth.err.storeNameEmpty; nameEl.value?.focus(); return }
  addBusy.value = true
  addErr.value = ''
  try {
    await api.addShop(name)
    newName.value = ''
    adding.value = false
    await load(true)
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) return toLogin()
    addErr.value = e instanceof ApiError && e.status === 429 ? uz.auth.err.too_many + (e.retryAfter ? ' ' + uz.auth.err.retryIn(e.retryAfter) : '') : e instanceof ApiError && e.network ? uz.auth.err.network : c.addShopFail
    nameEl.value?.focus()
  } finally {
    addBusy.value = false
  }
}

const onFocus = () => { if (status.value === 'ready') load(true) }
onMounted(() => { load(); window.addEventListener('focus', onFocus) })
onBeforeUnmount(() => window.removeEventListener('focus', onFocus))
</script>
<template>
  <section class="wrap py-8 sm:py-12">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="min-w-0">
        <h1 class="text-3xl font-extrabold tracking-tight">{{ c.title }}</h1>
        <p v-if="me" class="num mt-1 break-words text-mute">{{ formatUzPhone(me.phone) }}</p>
      </div>
      <button type="button" class="btn btn-ghost btn-sm" @click="logout">{{ c.logout }}</button>
    </div>

    <div v-if="status === 'loading'" class="mt-8 grid gap-4 md:grid-cols-2" role="status" :aria-label="c.loading">
      <div v-for="i in 2" :key="i" class="h-40 animate-pulse rounded-2xl border border-line bg-card" />
    </div>

    <div v-else-if="status === 'error'" class="mt-8 rounded-2xl border border-line bg-card p-6">
      <p class="font-semibold text-danger" role="alert">{{ c.loadError }} {{ uz.auth.err.network }}</p>
      <button type="button" class="btn btn-primary btn-sm mt-4" @click="load()">{{ c.retry }}</button>
    </div>

    <template v-else-if="me">
      <h2 class="mt-8 text-lg font-extrabold">{{ c.shops }}</h2>
      <div v-if="me.shops.length === 0" class="mt-3 rounded-2xl border border-dashed border-line bg-card p-8 text-center">
        <p class="text-xl font-extrabold">{{ c.emptyTitle }}</p>
        <p class="mx-auto mt-2 max-w-md text-mute">{{ c.emptyText }}</p>
      </div>
      <div v-else class="mt-3 grid items-start gap-4 md:grid-cols-2">
        <ShopCard v-for="s in me.shops" :key="s.shop_id" :shop="s" @changed="load(true)" @unauthorized="toLogin" />
      </div>

      <div class="mt-4 grid items-start gap-4 md:grid-cols-2">
        <div class="rounded-2xl border border-line bg-card p-5">
          <button v-if="!adding" type="button" class="btn btn-primary btn-sm" @click="openAdd">{{ c.addShop }}</button>
          <form v-else novalidate @submit.prevent="addShop">
            <label for="newshop" class="label">{{ uz.auth.storeName }}</label>
            <input id="newshop" ref="nameEl" v-model="newName" class="field" type="text" autocomplete="organization" :placeholder="uz.auth.storeNamePh" :aria-invalid="addErr ? 'true' : undefined" aria-describedby="newshop-err" />
            <p id="newshop-err" class="mt-2 text-sm font-semibold text-danger" role="alert">{{ addErr }}</p>
            <div class="mt-3 flex flex-wrap gap-2">
              <button type="submit" class="btn btn-primary btn-sm gap-2" :disabled="addBusy"><span v-if="addBusy" class="spinner" aria-hidden="true" />{{ addBusy ? uz.auth.sending : c.addShopBtn }}</button>
              <button type="button" class="btn btn-ghost btn-sm" :disabled="addBusy" @click="adding = false; addErr = ''">{{ c.cancel }}</button>
            </div>
          </form>
        </div>
        <div class="rounded-2xl border border-dashed border-line p-5 opacity-90" aria-disabled="true">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <p class="font-extrabold">{{ c.plan.title }}</p>
            <span class="rounded-full bg-line/70 px-3 py-1 text-sm font-bold">{{ c.plan.badge }}</span>
          </div>
          <p class="mt-2 text-sm text-mute">{{ c.plan.text }}</p>
          <button type="button" class="btn btn-ghost btn-sm mt-3 cursor-not-allowed opacity-60" disabled>{{ c.plan.title }} — {{ c.plan.badge.toLowerCase() }}</button>
        </div>
      </div>
    </template>
  </section>
</template>
