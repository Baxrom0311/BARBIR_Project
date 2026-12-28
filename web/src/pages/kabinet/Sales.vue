<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { bo, exportUrl, failMessage, shell, type Sale } from '../../lib/backoffice'
import { formatDateTime, formatNum, formatSom, paymentLabel } from '../../lib/format'
import PeriodTabs from '../../components/bo/PeriodTabs.vue'
import StateBox from '../../components/bo/StateBox.vue'

const period = ref('today')
const payment = ref('')
const refund = ref('')
const receipt = ref('')
const rows = ref<Sale[]>([])
const next = ref<number | null>(null)
const loading = ref(true)
const more = ref(false)
const error = ref('')

const query = computed(() => ({ period: period.value, payment: payment.value, refund: refund.value, receipt: receipt.value.trim() }))

async function load(append = false) {
  if (append) more.value = true
  else loading.value = true
  error.value = ''
  try {
    const r = await bo(shell.shopId).sales({ ...query.value, offset: append ? next.value ?? 0 : 0, limit: 50 })
    rows.value = append ? [...rows.value, ...r.sales] : r.sales
    next.value = r.next_offset
  } catch (e) {
    error.value = failMessage(e)
  } finally {
    loading.value = false
    more.value = false
  }
}
watch([period, payment, refund], () => load())
onMounted(() => load())
const csv = computed(() => exportUrl(shell.shopId, 'sales', { period: period.value, payment: payment.value, refund: refund.value }))
</script>
<template>
  <div>
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h1 class="text-2xl font-extrabold tracking-tight sm:text-3xl">Savdo (cheklar)</h1>
      <a :href="csv" class="btn btn-ghost btn-sm" download data-test="csv">Excel (CSV)</a>
    </div>
    <p class="mt-1 text-sm text-mute">Sotuv va vozvrat faqat kassada qilinadi. Bu yerda cheklarni ko‘rasiz.</p>

    <div class="mt-4 flex flex-wrap items-end gap-3">
      <PeriodTabs v-model="period" />
      <div>
        <label for="s-pay" class="label">To‘lov</label>
        <select id="s-pay" v-model="payment" class="field !min-h-[44px]">
          <option value="">Hammasi</option><option value="cash">Naqd</option><option value="card">Karta</option>
          <option value="debt">Nasiya</option><option value="mixed">Aralash</option>
        </select>
      </div>
      <div>
        <label for="s-ref" class="label">Turi</label>
        <select id="s-ref" v-model="refund" class="field !min-h-[44px]">
          <option value="">Hammasi</option><option value="none">Sotuvlar</option><option value="only">Vozvratlar</option>
        </select>
      </div>
      <form class="flex items-end gap-2" @submit.prevent="load()">
        <div>
          <label for="s-rc" class="label">Chek raqami</label>
          <input id="s-rc" v-model="receipt" class="field num !min-h-[44px] w-32" inputmode="numeric" />
        </div>
        <button type="submit" class="btn btn-ghost btn-sm">Qidirish</button>
      </form>
    </div>

    <div class="mt-4">
      <StateBox :loading="loading" :error="rows.length ? '' : error" :empty="!rows.length" empty-text="Bu davrda chek yo‘q." @retry="load()">
        <ul class="divide-y divide-line overflow-hidden rounded-2xl border border-line bg-card">
          <li v-for="s in rows" :key="s.id">
            <RouterLink :to="{ path: '/kabinet/chek', query: { id: s.id } }" class="flex flex-wrap items-center gap-x-4 gap-y-1 px-4 py-3 hover:bg-line/30" data-test="sale-row">
              <span class="num w-24 font-bold">№ {{ s.receipt_number }}</span>
              <span class="num min-w-[9rem] text-sm text-mute">{{ formatDateTime(s.created_at) }}</span>
              <span class="min-w-0 flex-1 truncate text-sm">{{ s.cashier_name }}<span v-if="s.kassa_no" class="text-mute"> · Kassa {{ s.kassa_no }}</span></span>
              <span v-if="s.is_refund" class="rounded-md bg-danger-soft px-2 py-0.5 text-xs font-bold text-danger">Vozvrat</span>
              <span class="rounded-md bg-line/70 px-2 py-0.5 text-xs font-bold">{{ paymentLabel(s.payment_method) }}</span>
              <span class="num ml-auto font-extrabold" :class="s.is_refund ? 'text-danger' : ''">{{ formatSom(s.total_uzs) }}</span>
            </RouterLink>
          </li>
        </ul>
        <p class="num mt-2 text-sm text-mute">Ko‘rsatildi: {{ formatNum(rows.length) }}</p>
        <button v-if="next !== null" type="button" class="btn btn-ghost btn-sm mt-3" :disabled="more" @click="load(true)">{{ more ? 'Yuklanmoqda…' : 'Yana ko‘rsatish' }}</button>
        <p v-if="error" class="alert mt-3" role="alert">{{ error }}</p>
      </StateBox>
    </div>
  </div>
</template>
