<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { bo, failMessage, shell, type Dashboard } from '../../lib/backoffice'
import { formatDayShort, formatNum, formatQty, formatSom } from '../../lib/format'
import PeriodTabs from '../../components/bo/PeriodTabs.vue'
import StateBox from '../../components/bo/StateBox.vue'

const period = ref('today')
const data = ref<Dashboard | null>(null)
const loading = ref(true)
const error = ref('')

async function load() {
  loading.value = true
  error.value = ''
  try {
    data.value = await bo(shell.shopId).dashboard({ period: period.value })
  } catch (e) {
    error.value = failMessage(e)
  } finally {
    loading.value = false
  }
}
watch(period, load)
onMounted(load)

const maxDay = computed(() => Math.max(1, ...(data.value?.days ?? []).map((d) => d.revenue)))
const split = computed(() => {
  const d = data.value
  if (!d) return []
  const total = Math.max(1, Math.abs(d.cash) + Math.abs(d.card) + Math.abs(d.nasiya))
  return [
    { label: 'Naqd', value: d.cash, pct: Math.round((Math.abs(d.cash) * 100) / total) },
    { label: 'Karta', value: d.card, pct: Math.round((Math.abs(d.card) * 100) / total) },
    { label: 'Nasiya', value: d.nasiya, pct: Math.round((Math.abs(d.nasiya) * 100) / total) },
  ]
})
</script>
<template>
  <div>
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h1 class="text-2xl font-extrabold tracking-tight sm:text-3xl">Bosh sahifa</h1>
      <PeriodTabs v-model="period" />
    </div>

    <div class="mt-5">
      <StateBox :loading="loading && !data" :error="!data ? error : ''" @retry="load">
        <template v-if="data">
          <div class="grid grid-cols-2 gap-3 lg:grid-cols-4">
            <div class="rounded-2xl border border-line bg-card p-4">
              <p class="text-sm font-semibold text-mute">Tushum</p>
              <p class="num mt-1 text-xl font-extrabold sm:text-2xl" data-test="revenue">{{ formatSom(data.net_revenue) }}</p>
              <p v-if="data.refunds" class="num mt-1 text-xs text-mute">Vozvrat: {{ formatSom(data.refunds) }}</p>
            </div>
            <div class="rounded-2xl border border-line bg-card p-4">
              <p class="text-sm font-semibold text-mute">Yalpi foyda</p>
              <p class="num mt-1 text-xl font-extrabold sm:text-2xl">{{ formatSom(data.gross_profit) }}</p>
            </div>
            <div class="rounded-2xl border border-line bg-card p-4">
              <p class="text-sm font-semibold text-mute">Cheklar</p>
              <p class="num mt-1 text-xl font-extrabold sm:text-2xl" data-test="receipts">{{ formatNum(data.receipts) }}</p>
            </div>
            <div class="rounded-2xl border border-line bg-card p-4">
              <p class="text-sm font-semibold text-mute">O‘rtacha chek</p>
              <p class="num mt-1 text-xl font-extrabold sm:text-2xl">{{ formatSom(data.avg_check) }}</p>
            </div>
          </div>

          <div class="mt-4 grid gap-4 lg:grid-cols-3">
            <div class="rounded-2xl border border-line bg-card p-4 lg:col-span-2">
              <h2 class="font-extrabold">Kunlar bo‘yicha tushum</h2>
              <div v-if="data.days.length > 1" class="mt-4 flex h-40 items-end gap-1" role="img" :aria-label="`Kunlik tushum, ${data.days.length} kun`">
                <div v-for="d in data.days" :key="d.date" class="group relative flex h-full flex-1 flex-col justify-end">
                  <div class="rounded-t bg-brand/80" :style="{ height: Math.max(2, (Math.max(0, d.revenue) / maxDay) * 100) + '%' }" :title="`${formatDayShort(d.date)}: ${formatSom(d.revenue)}`" />
                </div>
              </div>
              <div v-if="data.days.length > 1" class="num mt-1 flex justify-between text-xs text-mute">
                <span>{{ formatDayShort(data.days[0].date) }}</span><span>{{ formatDayShort(data.days[data.days.length - 1].date) }}</span>
              </div>
              <p v-else class="mt-3 text-sm text-mute">Bir kunlik davr. Grafik uchun 7 yoki 30 kunni tanlang.</p>
            </div>
            <div class="rounded-2xl border border-line bg-card p-4">
              <h2 class="font-extrabold">To‘lov turlari</h2>
              <ul class="mt-3 space-y-3">
                <li v-for="s in split" :key="s.label">
                  <div class="flex justify-between text-sm"><span class="font-semibold">{{ s.label }}</span><span class="num">{{ formatSom(s.value) }}</span></div>
                  <div class="mt-1 h-2 rounded-full bg-line/60"><div class="h-2 rounded-full bg-brand" :style="{ width: s.pct + '%' }" /></div>
                </li>
              </ul>
            </div>
          </div>

          <div class="mt-4 grid gap-4 lg:grid-cols-3">
            <div class="rounded-2xl border border-line bg-card p-4 lg:col-span-2">
              <h2 class="font-extrabold">Eng ko‘p sotilgan tovarlar</h2>
              <p v-if="data.top_products.length === 0" class="mt-3 text-sm text-mute">Bu davrda sotuv yo‘q.</p>
              <ol v-else class="mt-3 divide-y divide-line">
                <li v-for="(t, i) in data.top_products" :key="t.product_id" class="flex items-center gap-3 py-2">
                  <span class="num w-6 text-right text-sm font-bold text-mute">{{ i + 1 }}</span>
                  <span class="min-w-0 flex-1 truncate font-semibold">{{ t.name || '—' }}</span>
                  <span class="num hidden text-sm text-mute sm:inline">{{ formatQty(t.qty, t.is_weighed ? 'kg' : 'dona') }}</span>
                  <span class="num text-sm font-bold">{{ formatSom(t.revenue) }}</span>
                </li>
              </ol>
            </div>
            <div class="space-y-3">
              <RouterLink to="/kabinet/tovarlar?filter=low" class="block rounded-2xl border border-line bg-card p-4 hover:border-ink/40">
                <p class="text-sm font-semibold text-mute">Kam qolgan tovarlar</p>
                <p class="num mt-1 text-xl font-extrabold" :class="data.low_stock_count ? 'text-warn' : ''">{{ formatNum(data.low_stock_count) }}</p>
              </RouterLink>
              <RouterLink to="/kabinet/hamkorlar?tab=customers" class="block rounded-2xl border border-line bg-card p-4 hover:border-ink/40">
                <p class="text-sm font-semibold text-mute">Mijozlar qarzi (nasiya)</p>
                <p class="num mt-1 text-xl font-extrabold">{{ formatSom(data.customer_debt_uzs) }}</p>
              </RouterLink>
              <RouterLink to="/kabinet/hamkorlar" class="block rounded-2xl border border-line bg-card p-4 hover:border-ink/40">
                <p class="text-sm font-semibold text-mute">Ta’minotchilarga qarz</p>
                <p class="num mt-1 text-xl font-extrabold">{{ formatSom(data.supplier_debt_uzs) }}</p>
              </RouterLink>
            </div>
          </div>
          <p v-if="error" class="alert mt-3" role="alert">{{ error }}</p>
        </template>
      </StateBox>
    </div>
  </div>
</template>
