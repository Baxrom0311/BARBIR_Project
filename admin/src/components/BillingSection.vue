<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import Badge from './Badge.vue'
import BillingDialog from './BillingDialog.vue'
import { api, ApiError, errorText, type Plan } from '../lib/api'
import {
  billingCan, CYCLE_LABEL, daysLabel, daysLeft, INVOICE_STATUS_LABEL, invoiceTone, METHOD_LABEL, SUB_STATUS_LABEL, subTone,
  type DialogKind, type Invoice, type Subscription,
} from '../lib/billing'
import { dt, uzs } from '../lib/format'

// Billing block of the tenant card: the shop's subscription, its invoices and the actions the admin's role allows.
// A server without billing (501) or an admin without rights (403) gets a short note; the rest of the card works.
const props = defineProps<{ shop: string; shopName?: string; plans: Plan[] }>()

const sub = ref<Subscription | null>(null)
const invoices = ref<Invoice[]>([])
const loading = ref(true)
const note = ref('')
const error = ref('')
const notice = ref('')
const dialog = ref<{ kind: DialogKind; invoice?: Invoice } | null>(null)

const can = computed(() => ({
  invoice: billingCan('createInvoice'), trial: billingCan('extendTrial'), paid: billingCan('markPaid'), plan: billingCan('changePlan'),
}))
const planName = (code: string) => props.plans.find((p) => p.code === code)?.name || code || '—'

async function load() {
  loading.value = true
  error.value = ''
  note.value = ''
  try {
    const [s, i] = await Promise.all([api.subscriptions({ shop: props.shop, limit: 1 }), api.invoices({ shop: props.shop, limit: 20 })])
    sub.value = s.subscriptions.find((x) => x.shop_id === props.shop) ?? null
    invoices.value = i.invoices
  } catch (e) {
    if (e instanceof ApiError && e.status === 501) note.value = 'Billing bu serverda yoqilmagan (PostgreSQL kerak).'
    else if (e instanceof ApiError && e.status === 403) note.value = "Obuna ma'lumotlarini ko'rishga huquqingiz yetarli emas."
    else error.value = errorText(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)
watch(() => props.shop, load)

async function done(msg: string) {
  dialog.value = null
  notice.value = msg
  await load()
}
</script>

<template>
  <section class="card" data-test="billing-section">
    <div class="mb-3 flex flex-wrap items-center justify-between gap-2">
      <h2 class="h2">Obuna va hisob-fakturalar</h2>
      <div v-if="!note" class="flex flex-wrap gap-2">
        <button v-if="can.trial && sub?.status !== 'active'" class="btn btn-ghost btn-xs" data-test="b-trial" @click="dialog = { kind: 'trial' }">
          {{ sub?.status === 'trialing' ? 'Sinovni uzaytirish' : 'Sinov boshlash' }}
        </button>
        <button v-if="can.invoice" class="btn btn-ghost btn-xs" data-test="b-invoice" @click="dialog = { kind: 'invoice' }">Hisob-faktura yaratish</button>
        <button v-if="can.plan && sub" class="btn btn-ghost btn-xs" data-test="b-plan" @click="dialog = { kind: 'plan' }">Tarifni o'zgartirish</button>
      </div>
    </div>
    <p v-if="loading" class="text-sm text-mute"><span class="spinner" /> Yuklanmoqda…</p>
    <p v-else-if="note" class="text-sm text-mute" data-test="billing-note">{{ note }}</p>
    <template v-else>
      <p v-if="error" class="alert-box mb-3" role="alert">{{ error }}</p>
      <p v-if="notice" class="ok-box mb-3" role="status">{{ notice }}</p>
      <div v-if="sub" class="grid gap-3 sm:grid-cols-2 lg:grid-cols-4" data-test="billing-sub">
        <div><div class="text-xs font-bold text-mute">TARIF</div><div class="mt-1 font-bold">{{ planName(sub.plan_code) }} · {{ CYCLE_LABEL[sub.billing_cycle] ?? sub.billing_cycle }}</div></div>
        <div><div class="text-xs font-bold text-mute">HOLAT</div><div class="mt-1"><Badge :tone="subTone(sub.status)">{{ SUB_STATUS_LABEL[sub.status] ?? sub.status }}</Badge></div></div>
        <div><div class="text-xs font-bold text-mute">DAVR TUGASHI</div><div class="mt-1 font-bold">{{ dt(sub.period_end) }}</div><div class="text-xs text-mute">{{ daysLabel(daysLeft(sub.period_end)) }}</div></div>
        <div><div class="text-xs font-bold text-mute">IMTIYOZ</div><div class="mt-1 font-bold">{{ sub.grace_until ? dt(sub.grace_until) : '—' }}</div></div>
      </div>
      <p v-else class="text-sm text-mute">Obuna yo'q: do'kon hali hisob-kitobga qo'shilmagan (bulut xizmatlari ochiq).</p>
      <p class="mt-2 text-xs text-mute">Obuna holati faqat bulut xizmatlariga (AI, telefon, veb tahrir) ta'sir qiladi: kassa har doim sotadi.</p>

      <div class="mt-4 overflow-x-auto">
        <p v-if="!invoices.length" class="text-sm text-mute">Hisob-faktura yo'q.</p>
        <table v-else class="tbl min-w-[720px]">
          <thead><tr><th>Raqam</th><th>Tarif / davr</th><th class="text-right">Summa</th><th>Holat</th><th>Yaratilgan</th><th>To'lov</th><th /></tr></thead>
          <tbody>
            <tr v-for="r in invoices" :key="r.id">
              <td class="font-mono text-xs font-bold">{{ r.number }}</td>
              <td>{{ planName(r.plan_code) }}<div class="text-xs text-mute">{{ CYCLE_LABEL[r.billing_cycle] ?? r.billing_cycle }} · {{ r.period_months }} oy</div></td>
              <td class="tnum whitespace-nowrap text-right">{{ uzs(r.amount_uzs) }}</td>
              <td><Badge :tone="invoiceTone(r.status)">{{ INVOICE_STATUS_LABEL[r.status] ?? r.status }}</Badge></td>
              <td class="whitespace-nowrap">{{ dt(r.created_at) }}</td>
              <td class="whitespace-nowrap text-xs">
                <template v-if="r.paid_at">{{ METHOD_LABEL[r.provider] ?? r.provider }}<div class="text-mute">{{ dt(r.paid_at) }}</div></template>
                <span v-else class="text-mute">—</span>
              </td>
              <td class="text-right">
                <button v-if="can.paid && r.status === 'open'" class="btn btn-primary btn-xs" :data-test="`b-mark-${r.number}`" @click="dialog = { kind: 'paid', invoice: r }">To'landi</button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </template>

    <BillingDialog
      v-if="dialog"
      :kind="dialog.kind" :shop="shop" :shop-name="shopName" :invoice="dialog.invoice" :plans="plans"
      :current-plan="sub?.plan_code" @close="dialog = null" @done="done"
    />
  </section>
</template>
