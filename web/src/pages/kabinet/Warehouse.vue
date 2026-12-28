<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { bo, exportUrl, failMessage, SAVED_NOTE, shell, type Intake, type Movement, type Party, type Product, type Writeoff } from '../../lib/backoffice'
import { formatDateTime, formatDelta, formatQty, formatSom, formatStock, parseIntInput } from '../../lib/format'
import StateBox from '../../components/bo/StateBox.vue'
import Notice from '../../components/bo/Notice.vue'
import ProductPicker from '../../components/bo/ProductPicker.vue'

// Ombor: movements journal, deliveries (kirim) and write-offs (hisobdan chiqarish). Every write is a delta event.
const route = useRoute()
const router = useRouter()
const tabs = [
  { value: 'harakatlar', label: 'Harakatlar' },
  { value: 'kirim', label: 'Kirim' },
  { value: 'chiqim', label: 'Hisobdan chiqarish' },
]
const tab = ref(tabs.some((t) => t.value === route.query.tab) ? String(route.query.tab) : 'harakatlar')
watch(tab, (t) => router.replace({ query: { ...route.query, tab: t } }))

const KIND: Record<string, string> = { kirim: 'Kirim', spisaniye: 'Hisobdan chiqarish', inventar: 'Inventarizatsiya', tuzatish: 'Tuzatish' }
const movements = ref<Movement[]>([])
const intakes = ref<Intake[]>([])
const writeoffs = ref<Writeoff[]>([])
const suppliers = ref<Party[]>([])
const loading = ref(true)
const error = ref('')

async function load() {
  loading.value = true
  error.value = ''
  const api = bo(shell.shopId)
  try {
    if (tab.value === 'harakatlar') movements.value = await api.movements(200)
    else if (tab.value === 'kirim') {
      const [i, s] = await Promise.all([api.intakes({ limit: 100 }), api.suppliers()])
      intakes.value = i.intakes
      suppliers.value = s.suppliers
    } else writeoffs.value = (await api.writeoffs({ limit: 100 })).writeoffs
  } catch (e) {
    error.value = failMessage(e)
  } finally {
    loading.value = false
  }
}
watch(tab, load)
onMounted(load)
const stockCsv = computed(() => exportUrl(shell.shopId, 'stock'))

// --- intake form ---
const inProduct = ref<Product | null>(null)
const inf = reactive({ packs: '', units: '', cost: '', costMode: 'blok' as 'blok' | 'dona', paid: '', paidFull: true, supplierId: '', supplierName: '', expiry: '', notes: '' })
const inBusy = ref(false)
const inOk = ref('')
const inErr = ref('')
const packQty = computed(() => (inProduct.value && !inProduct.value.is_weighed ? Math.max(1, inProduct.value.pack_qty) : 1))
const inTotal = computed(() => (parseIntInput(inf.packs) ?? 0) * packQty.value + (parseIntInput(inf.units) ?? 0))
const inCost = computed(() => {
  const c = parseIntInput(inf.cost) ?? 0
  const packs = parseIntInput(inf.packs) ?? 0
  const units = parseIntInput(inf.units) ?? 0
  if (inProduct.value?.is_weighed) return Math.round((c * inTotal.value) / 1000)
  if (inf.costMode === 'blok' && packQty.value > 1) return packs * c + units * Math.round(c / packQty.value)
  return c * inTotal.value
})
watch(inProduct, (p) => { inf.costMode = p && !p.is_weighed && p.pack_qty > 1 ? 'blok' : 'dona' })

async function saveIntake() {
  inOk.value = ''
  inErr.value = ''
  const p = inProduct.value
  if (!p) { inErr.value = 'Tovarni tanlang.'; return }
  const packs = parseIntInput(inf.packs || '0')
  const units = parseIntInput(inf.units || '0')
  const cost = parseIntInput(inf.cost || '0')
  if (packs === null || units === null || packs < 0 || units < 0 || inTotal.value <= 0) { inErr.value = 'Miqdorni kiriting.'; return }
  if (cost === null || cost < 0) { inErr.value = 'Kelish narxini kiriting.'; return }
  const paid = inf.paidFull ? undefined : parseIntInput(inf.paid || '0')
  if (paid === null) { inErr.value = 'To‘langan summani kiriting.'; return }
  inBusy.value = true
  try {
    const blok = inf.costMode === 'blok' && !p.is_weighed && packQty.value > 1
    const r = await bo(shell.shopId).createIntake({
      product_id: p.id, packs: p.is_weighed ? 0 : packs, units, ...(blok ? { pack_cost: cost } : { unit_cost: cost }),
      ...(paid !== undefined ? { paid_uzs: paid } : {}),
      ...(inf.supplierId ? { supplier_id: inf.supplierId } : inf.supplierName.trim() ? { supplier_name: inf.supplierName.trim() } : {}),
      ...(inf.expiry ? { expiry_date: inf.expiry } : {}), ...(inf.notes.trim() ? { notes: inf.notes.trim() } : {}),
    })
    inOk.value = `${SAVED_NOTE} Kirim: ${formatQty(r.total_base_qty, p.unit)}, ${formatSom(r.total_cost)}${r.debt_uzs ? `, qarz ${formatSom(r.debt_uzs)}` : ''}.`
    inProduct.value = r.product
    Object.assign(inf, { packs: '', units: '', paid: '', paidFull: true, notes: '', expiry: '' })
    load()
  } catch (e) {
    inErr.value = failMessage(e)
  } finally {
    inBusy.value = false
  }
}

// --- write-off form ---
const woProduct = ref<Product | null>(null)
const wo = reactive({ qty: '', reason: 'Singan' })
const woReasons = ['Singan', 'Muddati o‘tgan', 'Yo‘qolgan', 'O‘zimizga olindi', 'Namuna', 'Boshqa']
const woBusy = ref(false)
const woOk = ref('')
const woErr = ref('')
async function saveWriteoff() {
  woOk.value = ''
  woErr.value = ''
  const n = parseIntInput(wo.qty)
  if (!woProduct.value) { woErr.value = 'Tovarni tanlang.'; return }
  if (n === null || n <= 0) { woErr.value = 'Miqdorni kiriting.'; return }
  woBusy.value = true
  try {
    await bo(shell.shopId).createWriteoff({ product_id: woProduct.value.id, qty_base: n, reason: wo.reason })
    woOk.value = SAVED_NOTE
    wo.qty = ''
    woProduct.value = null
    load()
  } catch (e) {
    woErr.value = failMessage(e)
  } finally {
    woBusy.value = false
  }
}
</script>
<template>
  <div>
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h1 class="text-2xl font-extrabold tracking-tight sm:text-3xl">Ombor</h1>
      <a :href="stockCsv" class="btn btn-ghost btn-sm" download>Qoldiq (CSV)</a>
    </div>
    <div class="mt-4 flex gap-1 overflow-x-auto rounded-xl border border-line bg-card p-1" role="tablist" aria-label="Ombor bo‘limlari">
      <button v-for="t in tabs" :key="t.value" type="button" role="tab" :aria-selected="tab === t.value" class="min-h-[40px] whitespace-nowrap rounded-lg px-3 text-sm font-bold"
        :class="tab === t.value ? 'bg-brand text-[#04130d]' : 'text-mute hover:text-ink'" :data-test="`tab-${t.value}`" @click="tab = t.value">{{ t.label }}</button>
    </div>

    <div v-if="tab === 'kirim'" class="mt-4 rounded-2xl border border-line bg-card p-4">
      <h2 class="font-extrabold">Yangi kirim</h2>
      <form class="mt-3 grid gap-3 sm:grid-cols-2" novalidate data-test="intake-form" @submit.prevent="saveIntake">
        <div class="sm:col-span-2"><label for="in-p" class="label">Tovar</label><ProductPicker v-model="inProduct" input-id="in-p" /></div>
        <template v-if="inProduct">
          <div v-if="!inProduct.is_weighed && packQty > 1"><label for="in-packs" class="label">Blok ({{ packQty }} donadan)</label><input id="in-packs" v-model="inf.packs" class="field num" inputmode="numeric" data-test="packs" /></div>
          <div><label for="in-units" class="label">{{ inProduct.is_weighed ? 'Gramm' : 'Dona' }}</label><input id="in-units" v-model="inf.units" class="field num" inputmode="numeric" data-test="units" /></div>
          <div class="sm:col-span-2">
            <span class="label">Kelish narxi ({{ inProduct.is_weighed ? '1 kg' : inf.costMode === 'blok' ? '1 blok' : '1 dona' }})</span>
            <div class="flex flex-wrap items-center gap-2">
              <input v-model="inf.cost" class="field num max-w-[14rem]" inputmode="numeric" aria-label="Kelish narxi" data-test="cost" />
              <div v-if="!inProduct.is_weighed && packQty > 1" class="flex gap-1 rounded-xl border border-line p-1" role="radiogroup" aria-label="Narx nimaga">
                <button type="button" role="radio" :aria-checked="inf.costMode === 'blok'" class="min-h-[40px] rounded-lg px-3 text-sm font-bold" :class="inf.costMode === 'blok' ? 'bg-brand text-[#04130d]' : 'text-mute'" @click="inf.costMode = 'blok'">1 blok</button>
                <button type="button" role="radio" :aria-checked="inf.costMode === 'dona'" class="min-h-[40px] rounded-lg px-3 text-sm font-bold" :class="inf.costMode === 'dona' ? 'bg-brand text-[#04130d]' : 'text-mute'" @click="inf.costMode = 'dona'">1 dona</button>
              </div>
            </div>
            <p class="num mt-1 text-sm text-mute" data-test="intake-sum">Jami: {{ formatQty(inTotal, inProduct.unit) }} · {{ formatSom(inCost) }}</p>
          </div>
          <div><label for="in-sup" class="label">Ta’minotchi</label>
            <select id="in-sup" v-model="inf.supplierId" class="field">
              <option value="">— yangi yoki ko‘rsatilmagan —</option>
              <option v-for="s in suppliers" :key="s.id" :value="s.id">{{ s.name }}</option>
            </select>
          </div>
          <div v-if="!inf.supplierId"><label for="in-supn" class="label">Yangi ta’minotchi nomi</label><input id="in-supn" v-model="inf.supplierName" class="field" /></div>
          <div class="sm:col-span-2">
            <label class="flex min-h-[44px] items-center gap-3"><input v-model="inf.paidFull" type="checkbox" class="h-5 w-5" data-test="paid-full" /> To‘liq to‘landi</label>
            <div v-if="!inf.paidFull"><label for="in-paid" class="label">To‘langan summa (qolgani qarz)</label><input id="in-paid" v-model="inf.paid" class="field num max-w-[14rem]" inputmode="numeric" data-test="paid" /></div>
          </div>
          <div><label for="in-exp" class="label">Yaroqlilik muddati (ixtiyoriy)</label><input id="in-exp" v-model="inf.expiry" type="date" class="field" /></div>
          <div><label for="in-notes" class="label">Izoh</label><input id="in-notes" v-model="inf.notes" class="field" /></div>
        </template>
        <div class="sm:col-span-2">
          <button type="submit" class="btn btn-primary btn-sm gap-2" :disabled="inBusy" data-test="intake-save"><span v-if="inBusy" class="spinner" aria-hidden="true" />Kirimni saqlash</button>
          <Notice :ok="inOk" :error="inErr" />
        </div>
      </form>
    </div>

    <div v-if="tab === 'chiqim'" class="mt-4 rounded-2xl border border-line bg-card p-4">
      <h2 class="font-extrabold">Hisobdan chiqarish</h2>
      <p class="mt-1 text-sm text-mute">Singan, muddati o‘tgan yoki yo‘qolgan tovar. Zarar kelish narxida hisoblanadi.</p>
      <form class="mt-3 grid gap-3 sm:grid-cols-2" novalidate data-test="writeoff-form" @submit.prevent="saveWriteoff">
        <div class="sm:col-span-2"><label for="wo-p" class="label">Tovar</label><ProductPicker v-model="woProduct" input-id="wo-p" /></div>
        <div><label for="wo-q" class="label">Miqdor ({{ woProduct?.is_weighed ? 'gramm' : 'dona' }})</label><input id="wo-q" v-model="wo.qty" class="field num" inputmode="numeric" data-test="wo-qty" /></div>
        <div><label for="wo-r" class="label">Sabab</label><select id="wo-r" v-model="wo.reason" class="field"><option v-for="r in woReasons" :key="r" :value="r">{{ r }}</option></select></div>
        <div class="sm:col-span-2">
          <button type="submit" class="btn btn-primary btn-sm gap-2" :disabled="woBusy"><span v-if="woBusy" class="spinner" aria-hidden="true" />Hisobdan chiqarish</button>
          <Notice :ok="woOk" :error="woErr" />
        </div>
      </form>
    </div>

    <div class="mt-4">
      <StateBox :loading="loading" :error="error" @retry="load">
        <template v-if="tab === 'harakatlar'">
          <StateBox :empty="!movements.length" empty-text="Harakatlar hali yo‘q.">
            <ul class="divide-y divide-line rounded-2xl border border-line bg-card">
              <li v-for="m in movements" :key="m.id" class="flex flex-wrap items-center gap-x-4 gap-y-1 px-4 py-3">
                <span class="rounded-md bg-line/70 px-2 py-0.5 text-xs font-bold">{{ KIND[m.kind] ?? m.kind }}</span>
                <span class="min-w-0 flex-1 truncate font-semibold">{{ m.product_name }}</span>
                <span class="num font-bold" :class="m.qty_delta < 0 ? 'text-danger' : 'text-brand-ink'">{{ m.kind === 'inventar' ? m.qty_delta + ' ta tovar' : formatDelta(m.qty_delta) }}</span>
                <span class="num w-full text-xs text-mute sm:w-auto">{{ formatDateTime(m.created_at) }} · {{ m.actor || '—' }}<span v-if="m.note"> · {{ m.note }}</span></span>
              </li>
            </ul>
          </StateBox>
        </template>
        <template v-else-if="tab === 'kirim'">
          <StateBox :empty="!intakes.length" empty-text="Kirimlar hali yo‘q.">
            <ul class="divide-y divide-line rounded-2xl border border-line bg-card">
              <li v-for="i in intakes" :key="i.id" class="px-4 py-3">
                <div class="flex flex-wrap items-center gap-x-4">
                  <span class="min-w-0 flex-1 truncate font-semibold">{{ i.product_name }}</span>
                  <span class="num font-bold">{{ i.is_weighed ? formatQty(i.total_base_qty, 'kg') : formatStock(i.total_base_qty, i.pack_qty).main }}</span>
                  <span class="num font-bold">{{ formatSom(i.total_cost) }}</span>
                </div>
                <p class="num text-xs text-mute">{{ formatDateTime(i.created_at) }} · {{ i.supplier_name || 'Ta’minotchisiz' }}<span v-if="i.debt_uzs" class="font-semibold text-warn"> · qarz {{ formatSom(i.debt_uzs) }}</span> · {{ i.created_by }}</p>
              </li>
            </ul>
          </StateBox>
        </template>
        <template v-else>
          <StateBox :empty="!writeoffs.length" empty-text="Hisobdan chiqarilgan tovar yo‘q.">
            <ul class="divide-y divide-line rounded-2xl border border-line bg-card">
              <li v-for="w in writeoffs" :key="w.id" class="px-4 py-3">
                <div class="flex flex-wrap items-center gap-x-4">
                  <span class="min-w-0 flex-1 truncate font-semibold">{{ w.product_name }}</span>
                  <span class="num font-bold text-danger">−{{ formatQty(w.qty_base, w.is_weighed ? 'kg' : 'dona') }}</span>
                  <span class="num font-bold">{{ formatSom(w.total_loss) }}</span>
                </div>
                <p class="num text-xs text-mute">{{ formatDateTime(w.created_at) }} · {{ w.reason }} · {{ w.created_by }}</p>
              </li>
            </ul>
          </StateBox>
        </template>
      </StateBox>
    </div>
  </div>
</template>
