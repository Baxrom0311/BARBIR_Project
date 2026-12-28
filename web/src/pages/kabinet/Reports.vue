<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { bo, exportUrl, failMessage, shell, type Dashboard } from '../../lib/backoffice'
import { formatDate, formatNum, formatSom, tashkentToday } from '../../lib/format'
import StateBox from '../../components/bo/StateBox.vue'

// Period report (any range up to 366 days) and the Excel exports.
const today = tashkentToday()
const monthStart = today.slice(0, 8) + '01'
const from = ref(monthStart)
const to = ref(today)
const data = ref<Dashboard | null>(null)
const loading = ref(false)
const error = ref('')

async function load() {
  error.value = ''
  if (!from.value || !to.value || from.value > to.value) { error.value = 'Davrni to‘g‘ri tanlang.'; return }
  loading.value = true
  try {
    data.value = await bo(shell.shopId).dashboard({ from: from.value, to: to.value })
  } catch (e) {
    error.value = failMessage(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)
const salesCsv = computed(() => exportUrl(shell.shopId, 'sales', { from: from.value, to: to.value }))
const productsCsv = computed(() => exportUrl(shell.shopId, 'products'))
const stockCsv = computed(() => exportUrl(shell.shopId, 'stock'))
const margin = computed(() => (data.value && data.value.net_revenue > 0 ? Math.round((data.value.gross_profit * 1000) / data.value.net_revenue) / 10 : 0))
</script>
<template>
  <div>
    <h1 class="text-2xl font-extrabold tracking-tight sm:text-3xl">Hisobotlar</h1>
    <form class="mt-4 flex flex-wrap items-end gap-3" novalidate @submit.prevent="load">
      <div><label for="r-from" class="label">Boshlanishi</label><input id="r-from" v-model="from" type="date" class="field" data-test="from" /></div>
      <div><label for="r-to" class="label">Oxiri</label><input id="r-to" v-model="to" type="date" class="field" data-test="to" /></div>
      <button type="submit" class="btn btn-primary btn-sm" data-test="run">Ko‘rsatish</button>
    </form>

    <div class="mt-4">
      <StateBox :loading="loading && !data" :error="error" @retry="load">
        <template v-if="data">
          <p class="num text-sm text-mute">{{ formatDate(data.from + 'T00:00:00+05:00') }} — {{ formatDate(data.to + 'T00:00:00+05:00') }}</p>
          <div class="mt-2 grid grid-cols-2 gap-3 lg:grid-cols-4">
            <div class="rounded-2xl border border-line bg-card p-4"><p class="text-sm text-mute">Sof tushum</p><p class="num text-xl font-extrabold" data-test="net">{{ formatSom(data.net_revenue) }}</p></div>
            <div class="rounded-2xl border border-line bg-card p-4"><p class="text-sm text-mute">Yalpi foyda</p><p class="num text-xl font-extrabold">{{ formatSom(data.gross_profit) }}</p><p class="num text-xs text-mute">Marja {{ margin }}%</p></div>
            <div class="rounded-2xl border border-line bg-card p-4"><p class="text-sm text-mute">Cheklar / o‘rtacha</p><p class="num text-xl font-extrabold">{{ formatNum(data.receipts) }}</p><p class="num text-xs text-mute">{{ formatSom(data.avg_check) }}</p></div>
            <div class="rounded-2xl border border-line bg-card p-4"><p class="text-sm text-mute">Vozvrat / chegirma</p><p class="num text-xl font-extrabold">{{ formatSom(data.refunds) }}</p><p class="num text-xs text-mute">{{ formatSom(data.discounts) }}</p></div>
          </div>
          <div class="mt-4 overflow-x-auto rounded-2xl border border-line bg-card">
            <table class="w-full min-w-[480px] text-sm">
              <thead class="text-left text-mute"><tr><th class="px-4 py-2">Kun</th><th class="px-4 py-2 text-right">Cheklar</th><th class="px-4 py-2 text-right">Tushum</th><th class="px-4 py-2 text-right">Foyda</th></tr></thead>
              <tbody class="num divide-y divide-line">
                <tr v-for="d in data.days" :key="d.date"><td class="px-4 py-2">{{ formatDate(d.date + 'T00:00:00+05:00') }}</td><td class="px-4 py-2 text-right">{{ formatNum(d.receipts) }}</td><td class="px-4 py-2 text-right">{{ formatSom(d.revenue) }}</td><td class="px-4 py-2 text-right">{{ formatSom(d.profit) }}</td></tr>
              </tbody>
            </table>
          </div>
        </template>
      </StateBox>
    </div>

    <div class="mt-6 rounded-2xl border border-line bg-card p-4">
      <h2 class="font-extrabold">Eksport (Excel)</h2>
      <p class="mt-1 text-sm text-mute">CSV fayllar Excel’da to‘g‘ridan-to‘g‘ri ochiladi (UTF-8, “;” ajratuvchi).</p>
      <div class="mt-3 flex flex-wrap gap-2">
        <a :href="salesCsv" class="btn btn-ghost btn-sm" download data-test="csv-sales">Cheklar (tanlangan davr)</a>
        <a :href="productsCsv" class="btn btn-ghost btn-sm" download>Tovarlar katalogi</a>
        <a :href="stockCsv" class="btn btn-ghost btn-sm" download>Ombor qoldig‘i</a>
      </div>
    </div>
  </div>
</template>
