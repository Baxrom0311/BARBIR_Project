<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { bo, exportUrl, failMessage, shell, type Product } from '../../lib/backoffice'
import { formatNum, formatSom, formatStock } from '../../lib/format'
import StateBox from '../../components/bo/StateBox.vue'

const route = useRoute()
const filters = [
  { value: 'all', label: 'Hammasi' },
  { value: 'low', label: 'Kam qolgan' },
  { value: 'out', label: 'Tugagan' },
  { value: 'archived', label: 'Arxiv' },
]
const initial = String(route.query.filter ?? 'all')
const filter = ref(filters.some((f) => f.value === initial) ? initial : 'all')
const q = ref('')
const rows = ref<Product[]>([])
const next = ref<number | null>(null)
const loading = ref(true)
const more = ref(false)
const error = ref('')

async function load(append = false) {
  if (append) more.value = true
  else loading.value = true
  error.value = ''
  try {
    const r = await bo(shell.shopId).products({ q: q.value.trim(), filter: filter.value, offset: append ? next.value ?? 0 : 0, limit: 100 })
    rows.value = append ? [...rows.value, ...r.products] : r.products
    next.value = r.next_offset
  } catch (e) {
    error.value = failMessage(e)
  } finally {
    loading.value = false
    more.value = false
  }
}
let timer: ReturnType<typeof setTimeout> | undefined
watch(q, () => { clearTimeout(timer); timer = setTimeout(() => load(), 300) })
watch(filter, () => load())
onMounted(() => load())
const low = (p: Product) => p.stock_qty <= p.min_stock_qty
const csvProducts = computed(() => exportUrl(shell.shopId, 'products'))
</script>
<template>
  <div>
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h1 class="text-2xl font-extrabold tracking-tight sm:text-3xl">Tovarlar</h1>
      <div class="flex flex-wrap gap-2">
        <a :href="csvProducts" class="btn btn-ghost btn-sm" download>Excel (CSV)</a>
        <RouterLink to="/kabinet/tovar" class="btn btn-primary btn-sm" data-test="new-product">+ Yangi tovar</RouterLink>
      </div>
    </div>

    <div class="mt-4 flex flex-wrap items-center gap-3">
      <input v-model="q" type="search" class="field max-w-sm" placeholder="Nomi, shtrix-kod yoki SKU" aria-label="Tovar qidirish" data-test="search" />
      <div class="flex gap-1 overflow-x-auto rounded-xl border border-line bg-card p-1" role="tablist" aria-label="Filtr">
        <button v-for="f in filters" :key="f.value" type="button" role="tab" :aria-selected="filter === f.value"
          class="min-h-[40px] whitespace-nowrap rounded-lg px-3 text-sm font-bold" :class="filter === f.value ? 'bg-brand text-[#04130d]' : 'text-mute hover:text-ink'"
          @click="filter = f.value">{{ f.label }}</button>
      </div>
    </div>

    <div class="mt-4">
      <StateBox :loading="loading" :error="rows.length ? '' : error" :empty="!rows.length" empty-text="Tovar topilmadi." @retry="load()">
        <div class="hidden overflow-hidden rounded-2xl border border-line bg-card md:block">
          <table class="w-full text-sm">
            <thead class="text-left text-mute">
              <tr><th class="px-4 py-2">Tovar</th><th class="px-4 py-2">Qoldiq</th><th class="px-4 py-2 text-right">Kelish narxi</th><th class="px-4 py-2 text-right">Sotish narxi</th><th class="px-4 py-2 text-right">Blok narxi</th></tr>
            </thead>
            <tbody class="divide-y divide-line">
              <tr v-for="p in rows" :key="p.id" class="hover:bg-line/30">
                <td class="px-4 py-2">
                  <RouterLink :to="{ path: '/kabinet/tovar', query: { id: p.id } }" class="font-semibold hover:underline" data-test="product-row">{{ p.name }}</RouterLink>
                  <p class="num text-xs text-mute">{{ p.barcode }}<span v-if="p.sku"> · SKU {{ p.sku }}</span> · {{ p.category }}</p>
                </td>
                <td class="px-4 py-2" :class="low(p) ? 'text-warn' : ''">
                  <p class="num font-bold">{{ formatStock(p.stock_qty, p.pack_qty, p.unit).main }}</p>
                  <p class="num text-xs text-mute">{{ formatStock(p.stock_qty, p.pack_qty, p.unit).total }}</p>
                </td>
                <td class="num px-4 py-2 text-right">{{ formatSom(p.cost_price) }}</td>
                <td class="num px-4 py-2 text-right font-semibold">{{ formatSom(p.sale_price) }}</td>
                <td class="num px-4 py-2 text-right">{{ p.pack_sale_price ? formatSom(p.pack_sale_price) : '—' }}</td>
              </tr>
            </tbody>
          </table>
        </div>
        <ul class="space-y-2 md:hidden">
          <li v-for="p in rows" :key="p.id">
            <RouterLink :to="{ path: '/kabinet/tovar', query: { id: p.id } }" class="block rounded-2xl border border-line bg-card p-4">
              <p class="font-bold">{{ p.name }}</p>
              <p class="num text-xs text-mute">{{ p.barcode }}</p>
              <div class="mt-2 flex items-end justify-between gap-3">
                <div :class="low(p) ? 'text-warn' : ''"><p class="num font-bold">{{ formatStock(p.stock_qty, p.pack_qty, p.unit).main }}</p><p class="num text-xs text-mute">{{ formatStock(p.stock_qty, p.pack_qty, p.unit).total }}</p></div>
                <p class="num font-extrabold">{{ formatSom(p.sale_price) }}</p>
              </div>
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
