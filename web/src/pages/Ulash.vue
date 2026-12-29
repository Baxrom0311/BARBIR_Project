<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useHead } from '@unhead/vue'
import { uz } from '../i18n/uz'
import { api, ApiError, mapAuthError, normalizeDeviceCode, type DeviceCodeInfo } from '../lib/api'
import { checkSession, session } from '../lib/session'
import { STORE_NAME_MAX } from '../lib/validation'
import { bo } from '../lib/backoffice'
import { savedType } from '../lib/onboarding'
import AuthShell from '../components/AuthShell.vue'

// Kassa onboarding: the owner scanned the QR on a fresh kassa (or typed its 6-character code). They log in /
// sign up, pick the shop, business type and plan, and approve; the kassa notices on its own (it polls the server).
const u = uz.ulash
const route = useRoute()
const router = useRouter()
useHead({ title: `${u.meta} — ${uz.brand}`, meta: [{ name: 'robots', content: 'noindex' }] })

type Stage = 'loading' | 'login' | 'enter' | 'choose' | 'done' | 'denied'
const stage = ref<Stage>('loading')
const code = ref(normalizeDeviceCode(route.query.code))
const typed = ref('')
const info = ref<DeviceCodeInfo | null>(null)
const shopChoice = ref('') // shop id, or 'new'
const newName = ref('')
const businessType = ref('')
const plan = ref('bepul')
const busy = ref(false)
const error = ref('')
const doneShop = ref('')
const confirmDeny = ref(false)
// The type is preselected from the shop's saved profile (onboarding wizard / Sozlamalar) until the owner picks one.
const typeTouched = ref(false)

async function preselectType(shopId: string) {
  if (typeTouched.value || !shopId || shopId === 'new' || !info.value) return
  try {
    const m = await bo(shopId).modules()
    const t = savedType(m)
    if (m.configured && !typeTouched.value && shopChoice.value === shopId && info.value?.business_types.some((b) => b.code === t)) businessType.value = t
  } catch { /* no hint: the owner picks */ }
}
watch(shopChoice, (id, old) => {
  if (typeTouched.value) return
  if (old && old !== id) businessType.value = ''
  void preselectType(id)
})

const nextPath = computed(() => (code.value ? `/ulash?code=${code.value}` : '/ulash'))
const signupLink = computed(() => ({ path: '/royxat', query: { next: nextPath.value } }))
const loginLink = computed(() => ({ path: '/kirish', query: { next: nextPath.value } }))
const minutesLeft = computed(() => Math.max(1, Math.ceil((info.value?.expires_in ?? 0) / 60)))
const pretty = (c: string) => (c.length === 6 ? `${c.slice(0, 3)} ${c.slice(3)}` : c)

function errText(e: unknown): string {
  if (e instanceof ApiError && !e.network && e.status !== 429 && e.status !== 503) {
    const m = (u.err as Record<string, string>)[e.code]
    if (m) return m
  }
  return mapAuthError(e).message
}

async function lookup() {
  error.value = ''
  busy.value = true
  try {
    const res = await api.deviceCode(code.value)
    info.value = res
    shopChoice.value = res.shops.length === 1 ? res.shops[0].shop_id : res.shops.length === 0 ? 'new' : ''
    stage.value = 'choose'
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) { session.status = 'out'; stage.value = 'login'; return }
    error.value = errText(e)
    stage.value = 'enter'
  } finally {
    busy.value = false
  }
}

async function submitCode() {
  const c = normalizeDeviceCode(typed.value)
  if (!c) { error.value = u.err.invalid_or_expired; return }
  code.value = c
  router.replace({ path: '/ulash', query: { code: c } })
  await lookup()
}

async function approve() {
  if (busy.value || !info.value) return
  error.value = ''
  const name = newName.value.trim()
  if (!shopChoice.value || !businessType.value || !plan.value) { error.value = u.err.choose; return }
  if (shopChoice.value === 'new' && (!name || name.length > STORE_NAME_MAX)) {
    error.value = name ? uz.auth.err.storeNameLong : uz.auth.err.storeNameEmpty
    return
  }
  busy.value = true
  try {
    const res = await api.approveDevice({
      code: code.value,
      ...(shopChoice.value === 'new' ? { store_name: name } : { shop_id: shopChoice.value }),
      business_type: businessType.value,
      plan: plan.value,
    })
    doneShop.value = res.store_name
    stage.value = 'done'
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) { session.status = 'out'; stage.value = 'login'; return }
    error.value = errText(e)
  } finally {
    busy.value = false
  }
}

async function deny() {
  if (busy.value) return
  busy.value = true
  error.value = ''
  try {
    await api.denyDevice(code.value)
    stage.value = 'denied'
  } catch (e) {
    error.value = errText(e)
  } finally {
    busy.value = false
    confirmDeny.value = false
  }
}

onMounted(async () => {
  await checkSession()
  if (session.status !== 'in') { stage.value = 'login'; return }
  if (!code.value) { stage.value = 'enter'; return }
  await lookup()
})
</script>
<template>
  <AuthShell :title="u.title" :lead="u.lead">
    <div v-if="stage === 'loading'" class="h-32 animate-pulse rounded-xl bg-line/40" role="status" :aria-label="uz.cabinet.loading" />

    <div v-else-if="stage === 'login'" class="space-y-4" data-test="login">
      <p v-if="code" class="num text-center text-2xl font-extrabold tracking-[0.3em]">{{ pretty(code) }}</p>
      <p class="text-mute">{{ u.needLogin }}</p>
      <RouterLink :to="signupLink" class="btn btn-primary w-full">{{ u.toSignup }}</RouterLink>
      <RouterLink :to="loginLink" class="btn btn-ghost w-full">{{ u.toLogin }}</RouterLink>
    </div>

    <form v-else-if="stage === 'enter'" class="space-y-4" novalidate data-test="enter" @submit.prevent="submitCode">
      <div v-if="error" class="alert" role="alert">{{ error }}</div>
      <div>
        <label for="devcode" class="label">{{ u.codeLabel }}</label>
        <input id="devcode" v-model="typed" class="field num text-center text-2xl font-extrabold uppercase tracking-[0.3em]" type="text" inputmode="text" autocomplete="one-time-code" maxlength="9" :placeholder="u.codePh" />
        <p class="mt-1.5 text-sm text-mute">{{ u.codeHint }}</p>
      </div>
      <button type="submit" class="btn btn-primary w-full gap-2" :disabled="busy"><span v-if="busy" class="spinner" aria-hidden="true" />{{ u.codeBtn }}</button>
    </form>

    <form v-else-if="stage === 'choose' && info" class="space-y-5" novalidate data-test="choose" @submit.prevent="approve">
      <div class="rounded-xl border border-line bg-canvas p-4">
        <p class="text-sm font-bold text-mute">{{ u.device }}</p>
        <p class="mt-1 break-words text-lg font-extrabold" data-test="device">{{ info.device_name }}</p>
        <p class="num mt-1 text-sm text-mute">{{ u.deviceTail }}: …{{ info.device_id_tail }} · {{ u.ip }}: {{ info.ip }}</p>
        <p class="num mt-1 text-sm text-mute">{{ pretty(info.user_code) }} · {{ u.expiresIn(minutesLeft) }}</p>
      </div>

      <fieldset>
        <legend class="label">{{ u.shopTitle }}</legend>
        <div class="space-y-2">
          <label v-for="s in info.shops" :key="s.shop_id" class="flex min-h-[48px] cursor-pointer items-center gap-3 rounded-xl border border-line px-4" :class="shopChoice === s.shop_id ? 'border-ink' : ''">
            <input v-model="shopChoice" type="radio" name="shop" :value="s.shop_id" class="h-5 w-5" />
            <span class="break-words font-semibold">{{ s.store_name }}</span>
          </label>
          <label class="flex min-h-[48px] cursor-pointer items-center gap-3 rounded-xl border border-dashed border-line px-4" :class="shopChoice === 'new' ? 'border-ink' : ''">
            <input v-model="shopChoice" type="radio" name="shop" value="new" class="h-5 w-5" data-test="shop-new" />
            <span class="font-semibold">{{ u.newShop }}</span>
          </label>
          <div v-if="shopChoice === 'new'">
            <label for="newshop" class="label sr-only">{{ u.newShopName }}</label>
            <input id="newshop" v-model="newName" class="field" type="text" autocomplete="organization" :maxlength="STORE_NAME_MAX + 20" :placeholder="uz.auth.storeNamePh" />
          </div>
        </div>
      </fieldset>

      <fieldset>
        <legend class="label">{{ u.typeTitle }}</legend>
        <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
          <label v-for="b in info.business_types" :key="b.code" class="flex min-h-[48px] cursor-pointer items-center gap-3 rounded-xl border border-line px-4" :class="businessType === b.code ? 'border-ink' : ''">
            <input v-model="businessType" type="radio" name="btype" :value="b.code" class="h-5 w-5" :data-test="'type-' + b.code" @change="typeTouched = true" />
            <span class="font-semibold">{{ b.name }}</span>
          </label>
        </div>
      </fieldset>

      <fieldset>
        <legend class="label">{{ u.planTitle }}</legend>
        <div class="grid grid-cols-2 gap-2">
          <label v-for="p in info.plans" :key="p.code" class="flex min-h-[48px] cursor-pointer items-center gap-3 rounded-xl border border-line px-4" :class="plan === p.code ? 'border-ink' : ''">
            <input v-model="plan" type="radio" name="plan" :value="p.code" class="h-5 w-5" :data-test="'plan-' + p.code" />
            <span class="font-semibold">{{ p.name }}</span>
          </label>
        </div>
        <p class="mt-1.5 text-sm text-mute">{{ u.planNote }}</p>
      </fieldset>

      <div v-if="error" class="alert" role="alert">{{ error }}</div>
      <button type="submit" class="btn btn-primary w-full gap-2" :disabled="busy" data-test="approve"><span v-if="busy" class="spinner" aria-hidden="true" />{{ busy ? u.approving : u.approve }}</button>
      <div class="text-center text-sm text-mute">
        <template v-if="!confirmDeny">{{ u.notMine }} <button type="button" class="font-bold text-danger underline" @click="confirmDeny = true">{{ u.deny }}</button></template>
        <template v-else>{{ u.denyAsk }} <button type="button" class="font-bold text-danger underline" data-test="deny" @click="deny">{{ u.deny }}</button></template>
      </div>
    </form>

    <div v-else-if="stage === 'done'" class="space-y-4 text-center" role="status" data-test="done">
      <p class="text-2xl font-extrabold">{{ u.doneTitle }}</p>
      <p class="text-mute">{{ u.doneText(doneShop) }}</p>
      <RouterLink to="/kabinet" class="btn btn-ghost w-full">{{ u.toCabinet }}</RouterLink>
    </div>

    <div v-else-if="stage === 'denied'" class="space-y-4 text-center" role="status" data-test="denied">
      <p class="text-2xl font-extrabold">{{ u.deniedTitle }}</p>
      <p class="text-mute">{{ u.deniedText }}</p>
    </div>
  </AuthShell>
</template>
