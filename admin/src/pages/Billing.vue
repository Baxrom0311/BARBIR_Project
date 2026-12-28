<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import Badge from '../components/Badge.vue'
import BillingDialog from '../components/BillingDialog.vue'
import { api, ApiError, errorText, type Plan, type Tenant } from '../lib/api'
import {
  billingCan, CYCLE_LABEL, daysLabel, daysLeft, INVOICE_STATUS_LABEL, INVOICE_STATUSES, invoiceTone, METHOD_LABEL,
  SUB_STATUS_LABEL, SUB_STATUSES, subTone, type DialogKind, type Invoice, type Subscription,
} from '../lib/billing'
import { dt, uzs } from '../lib/format'

// Obunalar: every shop's subscription and every invoice, with the vendor actions each admin role may do
// (support: invoice, trial; owner: mark paid, change plan). Readonly admins only look.
const route = useRoute()
const router = useRouter()

const tab = ref<'subs' | 'invoices'>(route.query.tab === 'invoices' ? 'invoices' : 'subs')
const subStatus = ref(typeof route.query.status === 'string' ? route.query.status : '')
const invStatus = ref(typeof route.query.inv === 'string' ? route.query.inv : 'open')
const q = ref(typeof route.query.q === 'string' ? route.query.q : '')
const endingOnly = ref(false)

const subs = ref<Subscription[]>([])
const invoices = ref<Invoice[]>([])
const tenants = ref<Tenant[]>([])
const plans = ref<Plan[]>([])
const loading = ref(false)
const error = ref('')
const forbidden = ref(false)
const notice = ref('')
const dialog = ref<{ kind: DialogKind; shop: string; invoice?: Invoice | null; currentPlan?: string } | null>(null)

const can = computed(() => ({
  invoice: billingCan('createInvoice'), trial: billingCan('extendTrial'), paid: billingCan('markPaid'), plan: billingCan('changePlan'),
}))

async function load() {
  loading.value = true
  error.value = ''
  forbidden.value = false
  try {
    const [s, i, t] = await Promise.allSettled([
      api.subscriptions({ status: subStatus.value, limit: 500 }),
      api.invoices({ status: invStatus.value, limit: 200 }),
      tenants.value.length ? Promise.resolve(null) : api.tenants(),
    ])
    if (t.status === 'fulfilled' && t.value) { tenants.value = t.value.tenants; plans.value = t.value.plans }
    const failed = [s, i].find((r) => r.status === 'rejected') as PromiseRejectedResult | undefined
    if (s.status === 'fulfilled') subs.value = s.value.subscriptions
    if (i.status === 'fulfilled') invoices.value = i.value.invoices
    if (failed) {
      if (failed.reason instanceof ApiError && failed.reason.status === 403) forbidden.value = true
      else error.value = errorText(failed.reason)
    }
  } finally {
    loading.value = false
  }
}
onMounted(load)
watch([subStatus, invStatus], load)
watch([tab, subStatus, invStatus, q], () => {
  const query: Record<string, string> = {}
  if (tab.value === 'invoices') query.tab = 'invoices'
  if (subStatus.value) query.status = subStatus.value
  if (invStatus.value !== 'open') query.inv = invStatus.value
  if (q.value.trim()) query.q = q.value.trim()
  void router.replace({ query })
})

const nameOf = (shop: string) => tenants.value.find((t) => t.shop_id === shop)?.name || ''
const planName = (code: string) => plans.value.find((p) => p.code === code)?.name || code || '—'

function matches(shop: string) {
  const s = q.value.trim().toLowerCase()
  if (!s) return true
  return shop.toLowerCase().includes(s) || nameOf(shop).toLowerCase().includes(s)
}
const subRows = computed(() => subs.value.filter((r) => {
  if (!matches(r.shop_id)) return false
  if (endingOnly.value) { const d = daysLeft(r.period_end); return d !== null && d <= 7 && r.status !== 'canceled' }
  return true
}))
const invRows = computed(() => invoices.value.filter((r) => matches(r.shop_id)))
const openTotal = computed(() => invoices.value.filter((r) => r.status === 'open').reduce((a, r) => a + r.amount_uzs, 0))

function open(kind: DialogKind, shop: string, extra: { invoice?: Invoice; currentPlan?: string } = {}) {
  notice.value = ''
  dialog.value = { kind, shop, ...extra }
}
async function done(msg: string) {
  dialog.value = null
  notice.value = msg
  await load()
}
</script>

<template>
  <div class="space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h1 class="h1">Obunalar</h1>
      <button class="btn btn-ghost btn-xs" :disabled="loading" @click="load">Yangilash</button>
    </div>

    <div class="flex gap-2" role="tablist">
      <button role="tab" class="btn btn-xs" :class="tab === 'subs' ? 'btn-primary' : 'btn-ghost'" :aria-selected="tab === 'subs'" data-test="tab-subs" @click="tab = 'subs'">
        Obunalar <span class="tnum">({{ subs.length }})</span>
      </button>
      <button role="tab" class="btn btn-xs" :class="tab === 'invoices' ? 'btn-primary' : 'btn-ghost'" :aria-selected="tab === 'invoices'" data-test="tab-invoices" @click="tab = 'invoices'">
        Hisob-fakturalar <span class="tnum">({{ invoices.length }})</span>
      </button>
    </div>

    <div v-if="forbidden" class="card text-center" data-test="forbidden">
      <p class="text-lg font-extrabold">Ruxsat yo'q</p>
      <p class="mt-1 text-sm text-mute">Bu bo'limni ko'rish uchun huquqingiz yetarli emas. Ega (owner) admindan rol so'rang.</p>
    </div>
    <p v-if="error" class="alert-box" role="alert">{{ error }}</p>
    <p v-if="notice" class="ok-box" role="status" data-test="notice">{{ notice }}</p>

    <template v-if="!forbidden">
      <div class="card grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
        <div>
          <label class="label" for="b-q">Qidirish</label>
          <input id="b-q" v-model="q" class="field" type="search" placeholder="Do'kon nomi yoki ID" />
        </div>
        <div v-if="tab === 'subs'">
          <label class="label" for="b-status">Holat</label>
          <select id="b-status" v-model="subStatus" class="field">
            <option value="">Hammasi</option>
            <option v-for="s in SUB_STATUSES" :key="s" :value="s">{{ SUB_STATUS_LABEL[s] }}</option>
          </select>
        </div>
        <label v-if="tab === 'subs'" class="flex min-h-[44px] items-center gap-2 self-end text-sm font-semibold">
          <input v-model="endingOnly" type="checkbox" class="h-5 w-5 accent-[#F97316]" />
          7 kun ichida tugaydi
        </label>
        <div v-if="tab === 'invoices'">
          <label class="label" for="b-inv">Holat</label>
          <select id="b-inv" v-model="invStatus" class="field">
            <option value="">Hammasi</option>
            <option v-for="s in INVOICE_STATUSES" :key="s" :value="s">{{ INVOICE_STATUS_LABEL[s] }}</option>
          </select>
        </div>
        <div v-if="tab === 'invoices'" class="self-end text-sm">
          <div class="text-xs font-bold text-mute">TO'LANMAGAN JAMI (ro'yxatda)</div>
          <div class="tnum text-lg font-extrabold">{{ uzs(openTotal) }}</div>
        </div>
      </div>

      <div v-if="tab === 'subs'" class="card overflow-x-auto p-0">
        <table class="tbl min-w-[860px]">
          <thead>
            <tr><th>Do'kon</th><th>Tarif</th><th>Holat</th><th>Davr tugashi</th><th>Imtiyoz</th><th /></tr>
          </thead>
          <tbody>
            <tr v-if="loading && !subRows.length"><td colspan="6" class="py-6 text-center text-mute"><span class="spinner" /> Yuklanmoqda…</td></tr>
            <tr v-else-if="!subRows.length"><td colspan="6" class="py-6 text-center text-mute">Obuna topilmadi.</td></tr>
            <tr v-for="r in subRows" :key="r.shop_id" class="hover:bg-canvas" :data-test="`sub-${r.shop_id}`">
              <td>
                <RouterLink :to="`/mijozlar/${encodeURIComponent(r.shop_id)}`" class="font-bold text-brand-ink underline">{{ nameOf(r.shop_id) || 'Nomsiz' }}</RouterLink>
                <div class="font-mono text-xs text-mute">{{ r.shop_id }}</div>
              </td>
              <td>{{ planName(r.plan_code) }}<div class="text-xs text-mute">{{ CYCLE_LABEL[r.billing_cycle] ?? r.billing_cycle }}</div></td>
              <td><Badge :tone="subTone(r.status)">{{ SUB_STATUS_LABEL[r.status] ?? r.status }}</Badge></td>
              <td class="whitespace-nowrap">{{ dt(r.period_end) }}<div class="text-xs text-mute">{{ daysLabel(daysLeft(r.period_end)) }}</div></td>
              <td class="whitespace-nowrap">{{ r.grace_until ? dt(r.grace_until) : '—' }}</td>
              <td class="whitespace-nowrap text-right">
                <button v-if="can.trial && r.status !== 'active'" class="btn btn-ghost btn-xs" @click="open('trial', r.shop_id)">Sinov</button>
                <button v-if="can.invoice" class="btn btn-ghost btn-xs ml-1" @click="open('invoice', r.shop_id, { currentPlan: r.plan_code })">Hisob-faktura</button>
                <button v-if="can.plan" class="btn btn-ghost btn-xs ml-1" @click="open('plan', r.shop_id, { currentPlan: r.plan_code })">Tarif</button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>

      <div v-else class="card overflow-x-auto p-0">
        <table class="tbl min-w-[920px]">
          <thead>
            <tr><th>Raqam</th><th>Do'kon</th><th>Tarif / davr</th><th class="text-right">Summa</th><th>Holat</th><th>Yaratilgan</th><th>To'lov</th><th /></tr>
          </thead>
          <tbody>
            <tr v-if="loading && !invRows.length"><td colspan="8" class="py-6 text-center text-mute"><span class="spinner" /> Yuklanmoqda…</td></tr>
            <tr v-else-if="!invRows.length"><td colspan="8" class="py-6 text-center text-mute">Hisob-faktura topilmadi.</td></tr>
            <tr v-for="r in invRows" :key="r.id" class="hover:bg-canvas" :data-test="`inv-${r.number}`">
              <td class="font-mono text-xs font-bold">{{ r.number }}</td>
              <td>
                <RouterLink :to="`/mijozlar/${encodeURIComponent(r.shop_id)}`" class="font-semibold text-brand-ink underline">{{ nameOf(r.shop_id) || r.shop_id }}</RouterLink>
              </td>
              <td>{{ planName(r.plan_code) }}<div class="text-xs text-mute">{{ CYCLE_LABEL[r.billing_cycle] ?? r.billing_cycle }} · {{ r.period_months }} oy</div></td>
              <td class="tnum whitespace-nowrap text-right">{{ uzs(r.amount_uzs) }}</td>
              <td><Badge :tone="invoiceTone(r.status)">{{ INVOICE_STATUS_LABEL[r.status] ?? r.status }}</Badge></td>
              <td class="whitespace-nowrap">{{ dt(r.created_at) }}<div class="text-xs text-mute">{{ r.created_by }}</div></td>
              <td class="whitespace-nowrap text-xs">
                <template v-if="r.paid_at">{{ METHOD_LABEL[r.provider] ?? r.provider }}<div class="text-mute">{{ dt(r.paid_at) }}</div></template>
                <span v-else class="text-mute">—</span>
              </td>
              <td class="whitespace-nowrap text-right">
                <button v-if="can.paid && r.status === 'open'" class="btn btn-primary btn-xs" :data-test="`mark-${r.number}`" @click="open('paid', r.shop_id, { invoice: r })">To'landi</button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </template>

    <BillingDialog
      v-if="dialog"
      :kind="dialog.kind" :shop="dialog.shop" :shop-name="nameOf(dialog.shop)" :invoice="dialog.invoice" :plans="plans"
      :current-plan="dialog.currentPlan" @close="dialog = null" @done="done"
    />
  </div>
</template>
