<script setup lang="ts">
import { computed, nextTick, onMounted, reactive, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useHead } from '@unhead/vue'
import { api, ApiError } from '../../lib/api'
import { session } from '../../lib/session'
import { bo, boError, currentShop, loadShell, selectShop, shell, type Modules, type ShopSettingValues } from '../../lib/backoffice'
import { KASSA_KEEPS_SELLING, planFeatures, priceLabel, type BillingOverview } from '../../lib/billing'
import {
  BUSINESS_TYPES, canGo, defaultSelection, initialStep, isCafeType, markOnboardingDone, MODULE_TEXT, modulesPayload,
  nextStep, planAction, prevStep, savedType, STEP_TITLE, stepIndex, STEPS, TYPE_NAME, visibleModules, type Step,
} from '../../lib/onboarding'
import { STORE_NAME_MAX } from '../../lib/validation'
import { CONTACT, KASSA_DOWNLOAD_PAGE, KASSA_DOWNLOAD_URL } from '../../config'

// Onboarding wizard of a new owner (lib/onboarding.ts has the rules). Lives outside the cabinet shell, so the shell's
// redirect can never loop back into itself. ?shop=<id> picks the shop, ?yangi=1 (right after signup) starts at step 1.
useHead({ title: 'Boshlash — Bari Biz!', meta: [{ name: 'robots', content: 'noindex' }] })
const route = useRoute()
const router = useRouter()

const status = ref<'loading' | 'ready' | 'error'>('loading')
const step = ref<Step>('shop')
const busy = ref(false)
const err = ref('')
const headEl = ref<HTMLElement | null>(null)

const shop = computed(() => currentShop())
const mods = ref<Modules | null>(null)
const f = reactive({ name: '', phone: '', address: '' })
const savedInfo = reactive({ name: '', phone: '', address: '' })
const type = ref('')
const selection = ref<Record<string, boolean>>({})
const selectionFor = ref('')
const billing = ref<BillingOverview | null>(null)
const billingState = ref<'idle' | 'loading' | 'ready' | 'none'>('idle')
const plan = ref('bepul')
const planNote = ref('')

const visible = computed(() => (mods.value ? visibleModules(mods.value.registry, type.value) : []))
const plans = computed(() => billing.value?.plans ?? [])
// The download page (checksum, SmartScreen note, steps) when an installer is published on this site or elsewhere.
const downloadUrl = /^(https:\/\/|\/)/.test(KASSA_DOWNLOAD_URL) ? KASSA_DOWNLOAD_PAGE : ''
const hasContact = !!(CONTACT.phone || CONTACT.telegram)

async function go(to: Step) {
  if (!canGo(step.value, to)) return
  err.value = ''
  step.value = to
  if (to === 'modules') ensureSelection()
  if (to === 'plan') void loadBilling()
  await nextTick()
  headEl.value?.focus()
}

function ensureSelection() {
  if (!mods.value || selectionFor.value === type.value) return
  // A configured shop reopening its own type sees what is on now; otherwise the type's defaults.
  if (mods.value.configured && savedType(mods.value) === type.value) {
    const on: Record<string, boolean> = {}
    for (const d of visibleModules(mods.value.registry, type.value)) on[d.code] = mods.value.effective.includes(d.code) || !!mods.value.modules[d.code]
    selection.value = on
  } else {
    selection.value = defaultSelection(mods.value.registry, mods.value.defaults, type.value)
  }
  selectionFor.value = type.value
}

function fail(e: unknown) {
  if (e instanceof ApiError && e.status === 401) {
    session.status = 'out'
    router.replace('/kirish')
    return
  }
  err.value = boError(e)
}

async function loadShopState() {
  mods.value = null
  if (!shell.shopId) return
  const b = bo(shell.shopId)
  const [m, s] = await Promise.allSettled([b.modules(), b.settings()])
  if (m.status === 'fulfilled') {
    mods.value = m.value
    type.value = m.value.configured ? savedType(m.value) : ''
  } else if (m.reason instanceof ApiError && m.reason.status === 401) {
    throw m.reason
  }
  const v = s.status === 'fulfilled' ? s.value.settings : null
  savedInfo.name = v?.store_name || shop.value?.store_name || ''
  savedInfo.phone = v?.store_phone ?? ''
  savedInfo.address = v?.receipt_address ?? ''
  Object.assign(f, savedInfo)
}

async function load() {
  status.value = 'loading'
  err.value = ''
  await loadShell()
  if (shell.status === 'out') { session.status = 'out'; router.replace('/kirish'); return }
  if (shell.status !== 'ready' || !shell.me) { status.value = 'error'; return }
  session.status = 'in'
  const want = typeof route.query.shop === 'string' ? route.query.shop : ''
  if (want && shell.me.shops.some((s) => s.shop_id === want)) selectShop(want)
  try {
    await loadShopState()
  } catch (e) {
    fail(e)
    return
  }
  step.value = initialStep({ hasShop: !!shell.shopId, configured: mods.value ? mods.value.configured : null, fresh: route.query.yangi === '1' })
  if (step.value === 'modules') ensureSelection()
  status.value = 'ready'
}
onMounted(load)

// --- step 1: shop ---
async function saveShop() {
  err.value = ''
  const name = f.name.trim()
  const phone = f.phone.trim()
  const address = f.address.trim()
  if (name.length < 2) { err.value = 'Do‘kon nomini kiriting (kamida 2 belgi).'; return }
  if (name.length > STORE_NAME_MAX) { err.value = `Do‘kon nomi ${STORE_NAME_MAX} belgidan oshmasin.`; return }
  if (address.length > 60) { err.value = 'Manzil 60 belgidan oshmasin.'; return }
  if (phone) {
    const d = phone.replace(/\D/g, '')
    if (!(d.length === 9 || (d.length === 12 && d.startsWith('998')))) { err.value = 'Telefon raqam noto‘g‘ri. Format: +998 90 123 45 67.'; return }
  }
  busy.value = true
  try {
    let created = false
    if (!shell.shopId) {
      const res = await api.addShop(name)
      await loadShell()
      selectShop(res.shop_id)
      created = true
      savedInfo.name = name
    }
    const changed: Partial<ShopSettingValues> = {}
    if (name !== savedInfo.name) changed.store_name = name
    if (phone !== savedInfo.phone) changed.store_phone = phone
    if (address !== savedInfo.address) changed.receipt_address = address
    if (Object.keys(changed).length) {
      await bo(shell.shopId).putSettings(changed)
      Object.assign(savedInfo, { name, phone, address })
    }
    if (created || !mods.value) await loadShopState()
    busy.value = false
    await go('type')
  } catch (e) {
    fail(e)
  } finally {
    busy.value = false
  }
}

// --- step 2: type ---
function pickType() {
  err.value = ''
  if (!type.value) { err.value = 'Biznes turini tanlang.'; return }
  if (!mods.value) { err.value = 'Modullar ro‘yxatini yuklab bo‘lmadi. Sahifani yangilab, qayta urining.'; return }
  void go('modules')
}

// --- step 3: modules ---
async function saveModules() {
  if (!mods.value) return
  err.value = ''
  busy.value = true
  try {
    mods.value = await bo(shell.shopId).putModules(modulesPayload(mods.value.registry, type.value, selection.value))
    selectionFor.value = type.value
    busy.value = false
    await go('plan')
  } catch (e) {
    fail(e)
  } finally {
    busy.value = false
  }
}

// --- step 4: plan ---
async function loadBilling() {
  if (billingState.value === 'ready' || billingState.value === 'loading' || !shell.shopId) return
  billingState.value = 'loading'
  try {
    billing.value = await bo(shell.shopId).billing()
    const cur = billing.value.subscription?.plan_code
    if (cur && billing.value.plans.some((p) => p.code === cur)) plan.value = cur
    billingState.value = 'ready'
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) return fail(e)
    billing.value = null
    billingState.value = 'none'
  }
}

async function savePlan() {
  err.value = ''
  planNote.value = ''
  if (planAction(plan.value, billing.value) === 'invoice') {
    busy.value = true
    try {
      await bo(shell.shopId).createInvoice(plan.value, 'monthly')
      planNote.value = 'Hisob-faktura yaratildi. To‘lashni shoshilmang: Kabinet → Obuna sahifasida istalgan vaqtda to‘laysiz.'
    } catch (e) {
      fail(e)
      return
    } finally {
      busy.value = false
    }
  }
  await go('connect')
}

// --- step 5 ---
function finish() {
  markOnboardingDone(shell.shopId)
  router.push('/kabinet')
}
function toUlash() {
  markOnboardingDone(shell.shopId)
  router.push('/ulash')
}
function skip() {
  void go('connect')
}
const back = computed(() => prevStep(step.value))
function goBack() {
  const b = prevStep(step.value)
  if (b) void go(b)
}
</script>
<template>
  <section class="wrap py-6 sm:py-10">
    <div class="mx-auto w-full max-w-3xl">
      <p class="text-sm font-bold text-brand-ink">Boshlash</p>
      <h1 class="mt-1 text-2xl font-extrabold tracking-tight sm:text-3xl">Do‘koningizni sozlaymiz</h1>
      <p class="mt-1 text-mute">5 ta qisqa qadam. Hammasini keyin Sozlamalarda o‘zgartirsa bo‘ladi.</p>

      <div v-if="status === 'loading'" class="mt-6 space-y-3" role="status" aria-label="Yuklanmoqda">
        <div class="h-10 animate-pulse rounded-xl bg-line/60" />
        <div class="h-48 animate-pulse rounded-2xl bg-line/60" />
      </div>

      <div v-else-if="status === 'error'" class="mt-6 rounded-2xl border border-line bg-card p-6">
        <p class="font-semibold text-danger" role="alert">Ma’lumotni yuklab bo‘lmadi. Internetga ulanishni tekshiring.</p>
        <button type="button" class="btn btn-primary btn-sm mt-4" @click="load">Qayta urinish</button>
      </div>

      <template v-else>
        <ol class="mt-6 grid grid-cols-5 gap-1.5" aria-label="Qadamlar" data-test="steps">
          <li v-for="(s, i) in STEPS" :key="s" class="min-w-0" :aria-current="s === step ? 'step' : undefined">
            <span class="block h-1.5 rounded-full" :class="stepIndex(s) <= stepIndex(step) ? 'bg-brand' : 'bg-line'" aria-hidden="true" />
            <span class="mt-1.5 block truncate text-xs font-bold" :class="s === step ? 'text-ink' : 'text-mute'"><span class="num">{{ i + 1 }}.</span> {{ STEP_TITLE[s] }}</span>
          </li>
        </ol>

        <div class="mt-5 rounded-2xl border border-line bg-card p-5 sm:p-6">
          <h2 ref="headEl" tabindex="-1" class="text-xl font-extrabold outline-none" data-test="step-title">
            <span class="num text-mute">{{ stepIndex(step) + 1 }}/5</span> {{ STEP_TITLE[step] }}
          </h2>

          <!-- 1. shop -->
          <form v-if="step === 'shop'" class="mt-4 space-y-4" novalidate data-test="step-shop" @submit.prevent="saveShop">
            <div>
              <label for="ob-name" class="label">Do‘kon nomi</label>
              <input id="ob-name" v-model="f.name" class="field" type="text" autocomplete="organization" :maxlength="STORE_NAME_MAX + 20" placeholder="Masalan: Baraka market" data-test="ob-name" />
              <p class="mt-1.5 text-sm text-mute">Chekda va kassada shu nom chiqadi.</p>
            </div>
            <div class="grid gap-4 sm:grid-cols-2">
              <div>
                <label for="ob-phone" class="label">Do‘kon telefoni <span class="font-normal text-mute">(ixtiyoriy)</span></label>
                <input id="ob-phone" v-model="f.phone" class="field num" type="tel" inputmode="tel" autocomplete="tel" placeholder="+998 90 123 45 67" data-test="ob-phone" />
              </div>
              <div>
                <label for="ob-addr" class="label">Manzil <span class="font-normal text-mute">(ixtiyoriy)</span></label>
                <input id="ob-addr" v-model="f.address" class="field" type="text" autocomplete="street-address" maxlength="60" placeholder="Masalan: Chilonzor, 9-kvartal" data-test="ob-address" />
              </div>
            </div>
            <p v-if="err" class="alert" role="alert">{{ err }}</p>
            <div class="flex flex-wrap items-center gap-2">
              <button type="submit" class="btn btn-primary gap-2" :disabled="busy" data-test="next"><span v-if="busy" class="spinner" aria-hidden="true" />Davom etish</button>
              <button type="button" class="btn btn-ghost btn-sm ml-auto" :disabled="busy" data-test="skip" @click="skip">O‘tkazib yuborish</button>
            </div>
          </form>

          <!-- 2. business type -->
          <form v-else-if="step === 'type'" class="mt-4 space-y-4" novalidate data-test="step-type" @submit.prevent="pickType">
            <fieldset>
              <legend class="mb-3 text-mute">Biznes turi qaysi ekranlar va tugmalar kerakligini belgilaydi.</legend>
              <div class="grid gap-3 sm:grid-cols-2">
                <label
                  v-for="t in BUSINESS_TYPES" :key="t.code"
                  class="flex min-h-[88px] cursor-pointer items-start gap-3 rounded-2xl border-2 p-4 transition-colors"
                  :class="type === t.code ? 'border-brand bg-brand-soft' : 'border-line hover:border-ink/30'"
                >
                  <input v-model="type" type="radio" name="ob-type" :value="t.code" class="mt-1 h-5 w-5 shrink-0" :data-test="'ob-type-' + t.code" />
                  <span class="min-w-0">
                    <span class="block text-lg font-extrabold">{{ t.name }}</span>
                    <span class="mt-0.5 block text-sm text-mute">{{ t.text }}</span>
                  </span>
                </label>
              </div>
            </fieldset>
            <p v-if="err" class="alert" role="alert">{{ err }}</p>
            <div class="flex flex-wrap items-center gap-2">
              <button v-if="back" type="button" class="btn btn-ghost btn-sm" @click="goBack">Orqaga</button>
              <button type="submit" class="btn btn-primary" data-test="next">Davom etish</button>
              <button type="button" class="btn btn-ghost btn-sm ml-auto" data-test="skip" @click="skip">O‘tkazib yuborish</button>
            </div>
          </form>

          <!-- 3. modules -->
          <form v-else-if="step === 'modules'" class="mt-4 space-y-4" novalidate data-test="step-modules" @submit.prevent="saveModules">
            <p class="text-mute"><b class="text-ink">{{ TYPE_NAME[type] }}</b> uchun kerakli modullar yoqib qo‘yildi. Keraksizini o‘chiring — ma’lumot o‘chmaydi, faqat yashiriladi.</p>
            <p v-if="isCafeType(type)" class="rounded-xl bg-warn-soft px-4 py-3 text-sm font-semibold text-warn">Kafe modullari kassani ulashda “{{ TYPE_NAME[type] }}” turi tanlanganda kassada ishga tushadi.</p>
            <ul class="grid gap-2 sm:grid-cols-2">
              <li v-for="d in visible" :key="d.code">
                <label class="flex min-h-[56px] cursor-pointer items-start gap-3 rounded-xl border p-3" :class="selection[d.code] ? 'border-brand' : 'border-line'">
                  <input v-model="selection[d.code]" type="checkbox" role="switch" class="mt-0.5 h-5 w-5 shrink-0" :data-test="'ob-mod-' + d.code" />
                  <span class="min-w-0"><span class="block font-semibold">{{ MODULE_TEXT[d.code]?.[0] ?? d.code }}</span><span class="block text-xs text-mute">{{ MODULE_TEXT[d.code]?.[1] ?? '' }}</span></span>
                </label>
              </li>
            </ul>
            <p class="text-sm text-mute">Sotuv, vozvrat, smena, ombor, kirim va hisobotlar har doim yoqiq.</p>
            <p v-if="err" class="alert" role="alert">{{ err }}</p>
            <div class="flex flex-wrap items-center gap-2">
              <button v-if="back" type="button" class="btn btn-ghost btn-sm" :disabled="busy" @click="goBack">Orqaga</button>
              <button type="submit" class="btn btn-primary gap-2" :disabled="busy" data-test="next"><span v-if="busy" class="spinner" aria-hidden="true" />Saqlash va davom etish</button>
              <button type="button" class="btn btn-ghost btn-sm ml-auto" :disabled="busy" data-test="skip" @click="skip">O‘tkazib yuborish</button>
            </div>
          </form>

          <!-- 4. plan -->
          <form v-else-if="step === 'plan'" class="mt-4 space-y-4" novalidate data-test="step-plan" @submit.prevent="savePlan">
            <div v-if="billingState === 'loading' || billingState === 'idle'" class="h-32 animate-pulse rounded-xl bg-line/60" role="status" aria-label="Yuklanmoqda" />
            <p v-else-if="billingState === 'none'" class="rounded-xl border border-line bg-canvas p-4 text-mute" data-test="plan-free">
              <b class="text-ink">Bepul</b> tarif bilan boshlaysiz. Pullik tariflar keyinroq Kabinet → Obuna sahifasida.
            </p>
            <fieldset v-else>
              <legend class="mb-3 text-mute">Bepul tarif bilan boshlash mumkin. Pullik tarif tanlansa, faqat hisob-faktura yaratiladi — to‘lov majburiy emas.</legend>
              <div class="grid gap-3 sm:grid-cols-2">
                <label
                  v-for="p in plans" :key="p.code"
                  class="flex cursor-pointer items-start gap-3 rounded-2xl border-2 p-4"
                  :class="plan === p.code ? 'border-brand bg-brand-soft' : 'border-line hover:border-ink/30'"
                >
                  <input v-model="plan" type="radio" name="ob-plan" :value="p.code" class="mt-1 h-5 w-5 shrink-0" :data-test="'ob-plan-' + p.code" />
                  <span class="min-w-0">
                    <span class="block text-lg font-extrabold">{{ p.name }}</span>
                    <span class="num block font-bold">{{ priceLabel(p, 'monthly') }}</span>
                    <span v-for="l in planFeatures(p.limits)" :key="l" class="block text-sm text-mute">{{ l }}</span>
                  </span>
                </label>
              </div>
              <p class="mt-3 text-sm text-mute">{{ KASSA_KEEPS_SELLING }}</p>
            </fieldset>
            <p v-if="err" class="alert" role="alert">{{ err }}</p>
            <div class="flex flex-wrap items-center gap-2">
              <button v-if="back" type="button" class="btn btn-ghost btn-sm" :disabled="busy" @click="goBack">Orqaga</button>
              <button type="submit" class="btn btn-primary gap-2" :disabled="busy || billingState === 'loading'" data-test="next"><span v-if="busy" class="spinner" aria-hidden="true" />Davom etish</button>
              <button type="button" class="btn btn-ghost btn-sm ml-auto" :disabled="busy" data-test="skip" @click="skip">O‘tkazib yuborish</button>
            </div>
          </form>

          <!-- 5. connect the kassa -->
          <div v-else class="mt-4 space-y-4" data-test="step-connect">
            <p v-if="planNote" class="rounded-xl bg-brand-soft px-4 py-3 text-sm font-semibold text-brand-ink" role="status">{{ planNote }}</p>
            <ol class="space-y-3">
              <li class="flex gap-3">
                <span class="num grid h-8 w-8 shrink-0 place-items-center rounded-full bg-brand-soft font-extrabold text-brand-ink" aria-hidden="true">1</span>
                <div class="min-w-0">
                  <p class="font-bold">Kassa dasturini o‘rnating (Windows 10/11)</p>
                  <RouterLink v-if="downloadUrl" :to="downloadUrl" target="_blank" class="btn btn-ghost btn-sm mt-2" data-test="download">Kassa dasturini yuklab olish</RouterLink>
                  <p v-else class="mt-1 text-sm text-mute" data-test="download-ask">
                    O‘rnatish faylini bizdan so‘rang<template v-if="hasContact">:
                      <a v-if="CONTACT.phone" :href="'tel:' + CONTACT.phone" class="num font-bold text-brand-ink underline">{{ CONTACT.phone }}</a>
                      <template v-if="CONTACT.phone && CONTACT.telegram"> · </template>
                      <a v-if="CONTACT.telegram" :href="'https://t.me/' + CONTACT.telegram.replace(/^@/, '')" class="font-bold text-brand-ink underline" rel="noopener">Telegram {{ CONTACT.telegram }}</a>
                    </template>.
                  </p>
                </div>
              </li>
              <li class="flex gap-3">
                <span class="num grid h-8 w-8 shrink-0 place-items-center rounded-full bg-brand-soft font-extrabold text-brand-ink" aria-hidden="true">2</span>
                <p class="min-w-0"><b>Kassani oching</b> — ekranda QR kod va 6 belgili kod chiqadi.</p>
              </li>
              <li class="flex gap-3">
                <span class="num grid h-8 w-8 shrink-0 place-items-center rounded-full bg-brand-soft font-extrabold text-brand-ink" aria-hidden="true">3</span>
                <p class="min-w-0"><b>QR kodni telefon kamerasi bilan skanerlang</b> yoki <span class="num">baribiz.uz/ulash</span> sahifasida kodni kiriting. {{ shop ? `“${shop.store_name}” do‘konini tanlab tasdiqlang.` : '' }}</p>
              </li>
            </ol>
            <div class="flex flex-wrap gap-2 pt-1">
              <button type="button" class="btn btn-primary" data-test="to-ulash" @click="toUlash">Kassa kodini kiritish</button>
              <button type="button" class="btn btn-ghost" data-test="finish" @click="finish">Kabinetga o‘tish</button>
              <button v-if="back" type="button" class="btn btn-ghost btn-sm sm:ml-auto" @click="goBack">Orqaga</button>
            </div>
          </div>
        </div>
      </template>
    </div>
  </section>
</template>
