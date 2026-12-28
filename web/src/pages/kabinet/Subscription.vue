<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { bo, currentShop, failMessage, shell } from '../../lib/backoffice'
import { ApiError } from '../../lib/api'
import { licenseBadge } from '../../lib/license'
import { formatDate, formatDateTime, formatSom } from '../../lib/format'
import {
  annualSaving, CYCLE_TEXT, invoiceStatus, invoiceTitle, KASSA_KEEPS_SELLING, payButtons, planFeatures, priceLabel,
  PROVIDER_TEXT, subscriptionState, toneClass, type BillingOverview, type Cycle, type Invoice, type PayLinks,
} from '../../lib/billing'
import { CONTACT } from '../../config'
import StateBox from '../../components/bo/StateBox.vue'
import Notice from '../../components/bo/Notice.vue'

// Owner subscription page: current plan and state, plan choice (monthly / annual = 10 months), invoices and the
// Payme / Click checkout links the server offers. A server without billing (404 / 501) shows "Tez orada".
const overview = ref<BillingOverview | null>(null)
const invoices = ref<Invoice[]>([])
const loading = ref(true)
const error = ref('')
const soon = ref(false)
const cycle = ref<Cycle>('monthly')
const busy = ref('')
const err = ref('')
const pay = ref<{ invoice: Invoice; links: PayLinks } | null>(null)

async function load() {
  loading.value = true
  error.value = ''
  soon.value = false
  try {
    const api = bo(shell.shopId)
    const [o, l] = await Promise.all([api.billing(), api.invoices()])
    overview.value = o
    invoices.value = l.invoices ?? []
    if (o.subscription?.billing_cycle === 'annual') cycle.value = 'annual'
  } catch (e) {
    overview.value = null
    if (e instanceof ApiError && (e.status === 404 || e.status === 501)) soon.value = true
    else error.value = failMessage(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)
watch(() => shell.shopId, () => { pay.value = null; err.value = ''; void load() })

const shop = computed(() => currentShop())
const badge = computed(() => (shop.value ? licenseBadge(shop.value.license) : null))
const sub = computed(() => overview.value?.subscription ?? null)
const state = computed(() => subscriptionState(sub.value))
const planName = computed(() => overview.value?.plan?.name ?? overview.value?.plans.find((p) => p.code === sub.value?.plan_code)?.name ?? sub.value?.plan_code ?? '—')
const plans = computed(() => overview.value?.plans ?? [])
const anyProvider = computed(() => !!overview.value && (overview.value.providers.payme || overview.value.providers.click))
const payBtns = computed(() => payButtons(pay.value?.links))

async function createInvoice(code: string) {
  err.value = ''
  busy.value = 'create:' + code
  try {
    const res = await bo(shell.shopId).createInvoice(code, cycle.value)
    pay.value = { invoice: res.invoice, links: res.pay_links }
    invoices.value = (await bo(shell.shopId).invoices()).invoices ?? []
  } catch (e) {
    err.value = failMessage(e)
  } finally {
    busy.value = ''
  }
}

async function openPay(inv: Invoice) {
  err.value = ''
  busy.value = 'pay:' + inv.id
  try {
    const res = await bo(shell.shopId).payLinks(inv.id)
    pay.value = { invoice: res.invoice, links: res.pay_links }
  } catch (e) {
    err.value = failMessage(e)
    if (e instanceof ApiError && e.code === 'invoice_not_payable') void load()
  } finally {
    busy.value = ''
  }
}
</script>
<template>
  <div>
    <h1 class="text-2xl font-extrabold tracking-tight sm:text-3xl">Obuna</h1>

    <StateBox class="mt-4" :loading="loading" :error="error" @retry="load">
      <!-- server without billing yet -->
      <template v-if="soon">
        <div v-if="shop" class="rounded-2xl border border-line bg-card p-5">
          <p class="text-sm font-semibold text-mute">Joriy holat</p>
          <p class="mt-1 text-xl font-extrabold" data-test="license">{{ badge?.text }}</p>
          <p v-if="shop.license.expires_at" class="num mt-1 text-sm text-mute">Amal qilish muddati: {{ formatDate(shop.license.expires_at) }}</p>
          <p class="num mt-1 text-sm text-mute">Qurilmalar: {{ shop.devices.active }}/{{ shop.devices.limit }}</p>
        </div>
        <div class="mt-4 rounded-2xl border border-dashed border-line p-6" data-test="soon">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <p class="text-lg font-extrabold">Tarif tanlash va to‘lov</p>
            <span class="rounded-full bg-line/70 px-3 py-1 text-sm font-bold">Tez orada</span>
          </div>
          <p class="mt-2 text-sm text-mute">Pullik tariflar va onlayn to‘lov tez orada shu yerda bo‘ladi. Hozir asosiy POS bepul ishlaydi.</p>
        </div>
      </template>

      <template v-else-if="overview">
        <!-- current state -->
        <section class="rounded-2xl border border-line bg-card p-5" data-test="current">
          <div class="flex flex-wrap items-start justify-between gap-3">
            <div>
              <p class="text-sm font-semibold text-mute">Joriy tarif</p>
              <p class="mt-1 text-xl font-extrabold" data-test="plan-name">{{ sub ? planName : 'Tanlanmagan' }}</p>
              <p v-if="sub" class="num mt-1 text-sm text-mute">
                {{ CYCLE_TEXT[sub.billing_cycle] ?? sub.billing_cycle }} · davr {{ formatDate(sub.period_start) }} — {{ formatDate(sub.period_end) }}
              </p>
            </div>
            <span class="rounded-full px-3 py-1 text-sm font-bold" :class="toneClass(state.tone)" data-test="status">{{ state.text }}</span>
          </div>
          <p class="mt-3 text-sm" data-test="explain">{{ state.explain }}</p>
          <p v-if="sub?.status === 'past_due' && sub.grace_until" class="num mt-1 text-sm text-mute">
            Imtiyozli muddat: {{ formatDate(sub.grace_until) }} gacha ({{ overview.grace_days }} kun).
          </p>
          <p v-else-if="sub && (sub.status === 'active' || sub.status === 'trialing')" class="mt-1 text-sm text-mute">
            Muddat tugagach to‘lov uchun yana {{ overview.grace_days }} kun imtiyoz beriladi.
          </p>
          <p class="mt-3 rounded-xl bg-brand-soft px-4 py-3 text-sm font-semibold text-brand-ink" data-test="kassa-note">
            {{ KASSA_KEEPS_SELLING }}
          </p>
        </section>

        <!-- plans -->
        <section class="mt-6">
          <div class="flex flex-wrap items-center justify-between gap-3">
            <h2 class="text-lg font-extrabold">Tarifni tanlang</h2>
            <div class="inline-flex rounded-xl border border-line bg-card p-1" role="group" aria-label="To‘lov davri">
              <button
                type="button" data-test="cycle-monthly" class="min-h-[40px] rounded-lg px-4 text-sm font-bold"
                :class="cycle === 'monthly' ? 'bg-brand text-[#04130d]' : 'text-mute'" :aria-pressed="cycle === 'monthly'"
                @click="cycle = 'monthly'"
              >Oylik</button>
              <button
                type="button" data-test="cycle-annual" class="min-h-[40px] rounded-lg px-4 text-sm font-bold"
                :class="cycle === 'annual' ? 'bg-brand text-[#04130d]' : 'text-mute'" :aria-pressed="cycle === 'annual'"
                @click="cycle = 'annual'"
              >Yillik · 2 oy bepul</button>
            </div>
          </div>
          <div class="mt-3 grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
            <article
              v-for="p in plans" :key="p.code" class="flex flex-col rounded-2xl border bg-card p-4"
              :class="sub?.plan_code === p.code ? 'border-brand' : 'border-line'" :data-test="`plan-${p.code}`"
            >
              <div class="flex items-center justify-between gap-2">
                <p class="text-lg font-extrabold">{{ p.name }}</p>
                <span v-if="sub?.plan_code === p.code" class="rounded-full bg-brand-soft px-2 py-0.5 text-xs font-bold text-brand-ink">Joriy</span>
              </div>
              <p class="num mt-2 text-xl font-extrabold" data-test="price">{{ priceLabel(p, cycle) }}</p>
              <p v-if="cycle === 'annual' && annualSaving(p) > 0" class="num text-xs font-semibold text-brand-ink">
                Tejaysiz: {{ formatSom(annualSaving(p)) }}
              </p>
              <ul class="mt-3 flex-1 space-y-1 text-sm text-mute">
                <li v-for="f in planFeatures(p.limits)" :key="f">• {{ f }}</li>
              </ul>
              <button
                v-if="p.monthly_uzs > 0" type="button" class="btn btn-primary btn-sm mt-4 w-full" :disabled="!!busy"
                :data-test="`create-${p.code}`" @click="createInvoice(p.code)"
              >
                <span v-if="busy === 'create:' + p.code" class="spinner mr-2" />Hisob-faktura yaratish
              </button>
              <p v-else class="mt-4 text-center text-sm text-mute">To‘lov kerak emas</p>
            </article>
          </div>
          <Notice :error="err" />
        </section>

        <!-- pay panel -->
        <section v-if="pay" class="mt-6 rounded-2xl border border-brand bg-card p-5" data-test="pay-panel">
          <div class="flex flex-wrap items-start justify-between gap-2">
            <div>
              <p class="font-extrabold">Hisob-faktura {{ pay.invoice.number }}</p>
              <p class="text-sm text-mute">{{ invoiceTitle(pay.invoice, plans) }}</p>
            </div>
            <p class="num text-xl font-extrabold">{{ formatSom(pay.invoice.amount_uzs) }}</p>
          </div>
          <div v-if="payBtns.length" class="mt-4 flex flex-wrap gap-3">
            <a
              v-for="b in payBtns" :key="b.provider" :href="b.url" target="_blank" rel="noopener noreferrer"
              class="btn btn-primary" :data-test="`link-${b.provider}`"
            >{{ b.label }}</a>
          </div>
          <p v-else class="mt-3 text-sm text-mute" data-test="no-online">
            Onlayn to‘lov hozircha ulanmagan. Bank o‘tkazmasi yoki naqd orqali to‘lang — pastdagi yo‘riqnomaga qarang.
          </p>
          <p class="mt-3 text-xs text-mute">To‘lov tushgach, obuna avtomatik uzaytiriladi. Sahifani yangilab holatni ko‘rishingiz mumkin.</p>
          <button type="button" class="btn btn-ghost btn-sm mt-3" @click="pay = null; load()">Yopish va yangilash</button>
        </section>

        <!-- invoices -->
        <section class="mt-6">
          <h2 class="text-lg font-extrabold">Hisob-fakturalar</h2>
          <p v-if="!invoices.length" class="mt-3 rounded-2xl border border-dashed border-line bg-card p-6 text-center text-mute" data-test="no-invoices">
            Hali hisob-faktura yo‘q.
          </p>
          <ul v-else class="mt-3 divide-y divide-line rounded-2xl border border-line bg-card" data-test="invoices">
            <li v-for="inv in invoices" :key="inv.id" class="flex flex-wrap items-center justify-between gap-3 p-4">
              <div class="min-w-0">
                <p class="font-bold">{{ inv.number }} <span class="font-normal text-mute">· {{ invoiceTitle(inv, plans) }}</span></p>
                <p class="num text-sm text-mute">
                  {{ formatDateTime(inv.created_at) }}
                  <template v-if="inv.status === 'paid'"> · to‘landi {{ formatDate(inv.paid_at) }}<template v-if="inv.provider"> ({{ PROVIDER_TEXT[inv.provider] ?? inv.provider }})</template></template>
                  <template v-else-if="inv.status === 'open'"> · muddati {{ formatDate(inv.due_at) }}</template>
                </p>
              </div>
              <div class="flex flex-wrap items-center gap-3">
                <span class="num font-extrabold">{{ formatSom(inv.amount_uzs) }}</span>
                <span class="rounded-full px-3 py-1 text-xs font-bold" :class="toneClass(invoiceStatus(inv.status).tone)">{{ invoiceStatus(inv.status).text }}</span>
                <button
                  v-if="inv.status === 'open'" type="button" class="btn btn-primary btn-sm" :disabled="!!busy"
                  :data-test="`pay-${inv.id}`" @click="openPay(inv)"
                >
                  <span v-if="busy === 'pay:' + inv.id" class="spinner mr-2" />To‘lash
                </button>
              </div>
            </li>
          </ul>
        </section>

        <!-- bank transfer -->
        <section class="mt-6 rounded-2xl border border-line bg-card p-5" data-test="bank-note">
          <h2 class="font-extrabold">Bank o‘tkazmasi yoki naqd (MChJ va YaTT uchun)</h2>
          <ol class="mt-2 list-decimal space-y-1 pl-5 text-sm text-mute">
            <li>Yuqorida tarif tanlab, hisob-faktura yarating.</li>
            <li>To‘lov maqsadiga hisob-faktura raqamini yozing (masalan, «BB-2026-000123 bo‘yicha obuna to‘lovi»).</li>
            <li>Rekvizitlar va shartnoma uchun biz bilan bog‘laning<template v-if="CONTACT.phone || CONTACT.telegram">: <span class="num font-semibold text-ink">{{ [CONTACT.phone, CONTACT.telegram].filter(Boolean).join(' · ') }}</span></template>.</li>
            <li>Pul tushgach, xodimimiz to‘lovni tasdiqlaydi va obuna uzaytiriladi.</li>
          </ol>
          <p v-if="!anyProvider" class="mt-3 text-xs text-mute">Payme va Click orqali onlayn to‘lov tez orada qo‘shiladi.</p>
        </section>
      </template>
    </StateBox>
  </div>
</template>
