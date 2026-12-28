<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { api, ApiError, errorText, type Plan } from '../lib/api'
import { CYCLE_LABEL, markPaidProblem, planPrice, trialDaysProblem, type Cycle, type DialogKind, type Invoice } from '../lib/billing'
import { dt, uzs } from '../lib/format'

// One billing action in a modal: mark an invoice paid (cash / bank + note), extend / start a trial, change the plan
// or open an invoice. The caller only shows the button when the admin's role allows it; a 403 from the server is
// still shown in plain words.

const props = defineProps<{
  kind: DialogKind; shop: string; shopName?: string; invoice?: Invoice | null; plans: Plan[]; currentPlan?: string
}>()
const emit = defineEmits<{ (e: 'close'): void; (e: 'done', message: string): void }>()

const method = ref<'cash' | 'bank'>('bank')
const reference = ref('')
const days = ref('14')
const planCode = ref(props.currentPlan ?? '')
const cycle = ref<Cycle>('monthly')
const busy = ref(false)
const error = ref('')
const paidPlans = computed(() => props.plans.filter((p) => p.price_uzs > 0))
const selected = computed(() => props.plans.find((p) => p.code === planCode.value))

onMounted(() => {
  if (props.kind === 'invoice' && !paidPlans.value.some((p) => p.code === planCode.value)) planCode.value = paidPlans.value[0]?.code ?? ''
  if (props.kind === 'plan' && !planCode.value) planCode.value = props.plans[0]?.code ?? ''
})

const title = computed(() => ({
  paid: "To'landi deb belgilash", trial: 'Sinovni boshlash / uzaytirish', plan: "Tarifni o'zgartirish", invoice: 'Hisob-faktura yaratish',
})[props.kind])

function explain(e: unknown): string {
  if (e instanceof ApiError && e.status === 403) return "Bu amal uchun huquqingiz yetarli emas. Ega (owner) roli kerak bo'lishi mumkin."
  return errorText(e)
}

async function submit() {
  error.value = ''
  busy.value = true
  try {
    if (props.kind === 'paid') {
      if (!props.invoice) return
      const p = markPaidProblem(method.value, reference.value)
      if (p) { error.value = p; return }
      await api.markPaid(props.invoice.id, { method: method.value, reference: reference.value.trim() })
      emit('done', `${props.invoice.number} to'langan deb belgilandi. Obuna uzaytirildi.`)
    } else if (props.kind === 'trial') {
      const n = Number(days.value)
      const p = trialDaysProblem(n)
      if (p) { error.value = p; return }
      const res = await api.extendTrial(props.shop, n)
      emit('done', `Sinov ${dt(res.subscription.period_end)} gacha.`)
    } else if (props.kind === 'plan') {
      if (!planCode.value) { error.value = 'Tarifni tanlang.'; return }
      await api.changePlan(props.shop, planCode.value)
      emit('done', `Tarif o'zgartirildi: ${selected.value?.name ?? planCode.value}.`)
    } else {
      if (!planCode.value) { error.value = 'Pullik tarifni tanlang.'; return }
      const res = await api.createInvoice(props.shop, { plan_code: planCode.value, billing_cycle: cycle.value })
      emit('done', `Hisob-faktura ${res.invoice.number}: ${uzs(res.invoice.amount_uzs)}.`)
    }
  } catch (e) {
    error.value = explain(e)
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <div class="fixed inset-0 z-50 grid place-items-center bg-black/50 p-4" role="dialog" aria-modal="true" :aria-label="title" @click.self="emit('close')">
    <form class="card w-full max-w-md space-y-3" data-test="billing-dialog" @submit.prevent="submit">
      <h2 class="h2">{{ title }}</h2>
      <p class="text-sm text-mute">{{ shopName || shop }}</p>

      <template v-if="kind === 'paid' && invoice">
        <p class="text-sm"><span class="font-bold">{{ invoice.number }}</span> · <span class="tnum">{{ uzs(invoice.amount_uzs) }}</span></p>
        <fieldset>
          <legend class="label">To'lov usuli</legend>
          <div class="flex gap-2">
            <label class="btn btn-ghost btn-xs flex-1" :class="method === 'bank' ? '!border-brand' : ''">
              <input v-model="method" type="radio" value="bank" name="method" class="accent-[#F97316]" /> Bank o'tkazmasi
            </label>
            <label class="btn btn-ghost btn-xs flex-1" :class="method === 'cash' ? '!border-brand' : ''">
              <input v-model="method" type="radio" value="cash" name="method" class="accent-[#F97316]" /> Naqd
            </label>
          </div>
        </fieldset>
        <div>
          <label class="label" for="bd-ref">Izoh (to'lov topshiriqnomasi raqami, kvitansiya)</label>
          <textarea id="bd-ref" v-model="reference" class="field min-h-[72px] py-2" maxlength="200" />
        </div>
        <p class="text-xs text-mute">Pul haqiqatan tushganini tekshiring: belgilangach obuna darhol uzaytiriladi va bu amal auditga yoziladi.</p>
      </template>

      <template v-else-if="kind === 'trial'">
        <div>
          <label class="label" for="bd-days">Necha kun qo'shilsin? (1–366)</label>
          <input id="bd-days" v-model="days" class="field tnum" type="number" min="1" max="366" inputmode="numeric" />
        </div>
        <p class="text-xs text-mute">Sinov davom etayotgan bo'lsa, kunlar uning oxiriga qo'shiladi; obuna yo'q yoki tugagan bo'lsa, bugundan yangi sinov boshlanadi. To'langan (faol) obunaga sinov berilmaydi.</p>
      </template>

      <template v-else-if="kind === 'plan'">
        <div>
          <label class="label" for="bd-plan">Yangi tarif</label>
          <select id="bd-plan" v-model="planCode" class="field">
            <option v-for="p in plans" :key="p.code" :value="p.code">{{ p.name }} ({{ p.price_uzs ? uzs(p.price_uzs) + ' / oy' : 'bepul' }})</option>
          </select>
        </div>
        <p class="text-xs text-mute">Darhol kuchga kiradi, qayta hisob-kitob yo'q: keyingi hisob-faktura yangi narxda. Bepul tarif to'xtatilgan obunani qayta faollashtiradi.</p>
      </template>

      <template v-else>
        <div>
          <label class="label" for="bd-iplan">Tarif</label>
          <select id="bd-iplan" v-model="planCode" class="field">
            <option v-for="p in paidPlans" :key="p.code" :value="p.code">{{ p.name }}</option>
          </select>
        </div>
        <div>
          <label class="label" for="bd-cycle">Davr</label>
          <select id="bd-cycle" v-model="cycle" class="field">
            <option value="monthly">{{ CYCLE_LABEL.monthly }} (1 oy)</option>
            <option value="annual">{{ CYCLE_LABEL.annual }} (12 oy, 10 oy narxida)</option>
          </select>
        </div>
        <p v-if="selected" class="tnum text-sm font-bold">Summa: {{ uzs(planPrice(selected.price_uzs, cycle)) }}</p>
      </template>

      <p v-if="error" class="alert-box" role="alert" data-test="dialog-error">{{ error }}</p>
      <div class="flex justify-end gap-2 pt-1">
        <button type="button" class="btn btn-ghost" @click="emit('close')">Bekor qilish</button>
        <button type="submit" class="btn btn-primary" :disabled="busy" data-test="dialog-submit"><span v-if="busy" class="spinner" />Tasdiqlash</button>
      </div>
    </form>
  </div>
</template>
