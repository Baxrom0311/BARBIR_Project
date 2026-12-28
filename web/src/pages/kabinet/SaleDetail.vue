<script setup lang="ts">
import { onMounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { bo, failMessage, shell, type Sale } from '../../lib/backoffice'
import { formatDateTime, formatNum, formatSom, paymentLabel } from '../../lib/format'
import StateBox from '../../components/bo/StateBox.vue'

const route = useRoute()
const sale = ref<Sale | null>(null)
const loading = ref(true)
const error = ref('')

async function load() {
  loading.value = true
  error.value = ''
  try {
    sale.value = await bo(shell.shopId).sale(String(route.query.id ?? ''))
  } catch (e) {
    error.value = failMessage(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)
watch(() => route.query.id, load)

function qtyText(it: { sold_as_pack: boolean; input_qty: number; base_qty: number; pack_qty: number }): string {
  if (it.sold_as_pack && it.pack_qty > 1) return `${formatNum(it.input_qty)} blok (${formatNum(it.base_qty)} dona)`
  return formatNum(it.base_qty)
}
</script>
<template>
  <div>
    <RouterLink to="/kabinet/savdo" class="text-sm font-semibold text-mute hover:text-ink">← Cheklar</RouterLink>
    <div class="mt-3"><StateBox :loading="loading" :error="error" @retry="load">
      <template v-if="sale">
        <div class="mt-3 flex flex-wrap items-center gap-3">
          <h1 class="num text-2xl font-extrabold tracking-tight">Chek № {{ sale.receipt_number }}</h1>
          <span v-if="sale.is_refund" class="rounded-md bg-danger-soft px-2 py-1 text-sm font-bold text-danger">Vozvrat</span>
        </div>
        <dl class="mt-4 grid grid-cols-2 gap-3 rounded-2xl border border-line bg-card p-4 text-sm sm:grid-cols-4">
          <div><dt class="text-mute">Sana</dt><dd class="num font-semibold">{{ formatDateTime(sale.created_at) }}</dd></div>
          <div><dt class="text-mute">Kassir</dt><dd class="font-semibold">{{ sale.cashier_name || '—' }}</dd></div>
          <div><dt class="text-mute">Kassa</dt><dd class="num font-semibold">{{ sale.kassa_no || '—' }}</dd></div>
          <div><dt class="text-mute">To‘lov</dt><dd class="font-semibold">{{ paymentLabel(sale.payment_method) }}</dd></div>
          <div v-if="sale.customer_name"><dt class="text-mute">Mijoz</dt><dd class="font-semibold">{{ sale.customer_name }}</dd></div>
        </dl>

        <div class="mt-4 overflow-x-auto rounded-2xl border border-line bg-card">
          <table class="w-full min-w-[560px] text-sm">
            <thead class="text-left text-mute"><tr><th class="px-4 py-2">Tovar</th><th class="px-4 py-2 text-right">Miqdor</th><th class="px-4 py-2 text-right">Narx</th><th class="px-4 py-2 text-right">Summa</th><th class="px-4 py-2 text-right">Foyda</th></tr></thead>
            <tbody class="divide-y divide-line">
              <tr v-for="it in sale.items" :key="it.id">
                <td class="px-4 py-2"><p class="font-semibold">{{ it.product_name || it.barcode }}</p><p class="num text-xs text-mute">{{ it.barcode }}</p></td>
                <td class="num px-4 py-2 text-right">{{ qtyText(it) }}</td>
                <td class="num px-4 py-2 text-right">{{ formatSom(it.unit_price) }}</td>
                <td class="num px-4 py-2 text-right font-semibold">{{ formatSom(it.line_total) }}</td>
                <td class="num px-4 py-2 text-right text-mute">{{ formatSom(it.line_profit) }}</td>
              </tr>
            </tbody>
          </table>
        </div>

        <dl class="num mt-4 ml-auto max-w-sm space-y-1 rounded-2xl border border-line bg-card p-4 text-sm">
          <div class="flex justify-between"><dt>Oraliq summa</dt><dd>{{ formatSom(sale.subtotal_uzs) }}</dd></div>
          <div v-if="sale.discount_uzs" class="flex justify-between"><dt>Chegirma</dt><dd>{{ formatSom(sale.discount_uzs) }}</dd></div>
          <div class="flex justify-between text-base font-extrabold"><dt>Jami</dt><dd data-test="total">{{ formatSom(sale.total_uzs) }}</dd></div>
          <div v-if="sale.cash_uzs" class="flex justify-between text-mute"><dt>Naqd</dt><dd>{{ formatSom(sale.cash_uzs) }}</dd></div>
          <div v-if="sale.card_uzs" class="flex justify-between text-mute"><dt>Karta</dt><dd>{{ formatSom(sale.card_uzs) }}</dd></div>
          <div v-if="sale.debt_uzs" class="flex justify-between text-mute"><dt>Nasiya</dt><dd>{{ formatSom(sale.debt_uzs) }}</dd></div>
          <div class="flex justify-between text-mute"><dt>Foyda</dt><dd>{{ formatSom(sale.net_profit_uzs) }}</dd></div>
        </dl>

        <div v-if="sale.refunds && sale.refunds.length" class="mt-4 rounded-2xl border border-line bg-card p-4">
          <h2 class="font-extrabold">Bu chek bo‘yicha vozvratlar</h2>
          <ul class="mt-2 divide-y divide-line">
            <li v-for="r in sale.refunds" :key="r.id">
              <RouterLink :to="{ path: '/kabinet/chek', query: { id: r.id } }" class="flex justify-between py-2 text-sm hover:underline">
                <span class="num">№ {{ r.receipt_number }} · {{ formatDateTime(r.created_at) }}</span><span class="num font-bold text-danger">{{ formatSom(r.total_uzs) }}</span>
              </RouterLink>
            </li>
          </ul>
        </div>
        <RouterLink v-if="sale.refund_of_sale_id" :to="{ path: '/kabinet/chek', query: { id: sale.refund_of_sale_id } }" class="btn btn-ghost btn-sm mt-4">Asl chekni ochish</RouterLink>
      </template>
    </StateBox></div>
  </div>
</template>
