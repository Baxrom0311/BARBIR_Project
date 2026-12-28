<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { bo, failMessage, SAVED_NOTE, shell, type Product, type QuickGroup, type QuickItem } from '../../lib/backoffice'
import ProductPicker from './ProductPicker.vue'
import Notice from './Notice.vue'

// Quick product buttons of the kassa sales screen (quick_products event): sections with products, in the order the
// cashier sees them. The whole layout is saved at once; a kassa change made meanwhile gives "stale" (reload first).
const groups = ref<QuickGroup[]>([])
const stamp = ref('')
const loading = ref(true)
const loadErr = ref('')
const busy = ref(false)
const ok = ref('')
const err = ref('')
const newName = ref('')
const picking = ref<Record<string, Product | null>>({})

function fill(g: QuickGroup[], updatedAt: string) {
  groups.value = g.map((x) => ({ ...x, items: [...x.items] }))
  stamp.value = updatedAt
}
async function load() {
  loading.value = true
  loadErr.value = ''
  try {
    const r = await bo(shell.shopId).quickProducts()
    fill(r.groups, r.updated_at)
  } catch (e) {
    loadErr.value = failMessage(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)

function addGroup() {
  err.value = ''
  const name = newName.value.trim()
  if (name.length < 2 || name.length > 40) { err.value = 'Bo‘lim nomi 2–40 belgi bo‘lsin.'; return }
  if (groups.value.some((g) => g.name.toLowerCase() === name.toLowerCase())) { err.value = 'Bunday bo‘lim bor.'; return }
  if (groups.value.length >= 12) { err.value = 'Bo‘limlar soni 12 tadan oshmasin.'; return }
  groups.value.push({ id: '', name, position: groups.value.length, items: [] })
  newName.value = ''
}
function move<T>(list: T[], i: number, d: number) {
  const j = i + d
  if (j < 0 || j >= list.length) return
  const [x] = list.splice(i, 1)
  list.splice(j, 0, x)
}
function picked(g: QuickGroup, key: string, p: Product | null) {
  if (!p) return
  if (!g.items.some((it) => it.product_id === p.id)) {
    if (g.items.length >= 60) { err.value = 'Bo‘limda 60 tagacha tovar bo‘ladi.'; return }
    const item: QuickItem = { product_id: p.id, name: p.name, barcode: p.barcode, sale_price: p.sale_price, active: p.is_active, missing: false }
    g.items.push(item)
  }
  picking.value[key] = null
}
const gkey = (g: QuickGroup, i: number) => g.id || `new-${i}`

async function save() {
  ok.value = ''
  err.value = ''
  busy.value = true
  try {
    const body = groups.value.map((g) => ({ ...(g.id ? { id: g.id } : {}), name: g.name.trim(), items: g.items.map((it) => it.product_id) }))
    const r = await bo(shell.shopId).putQuickProducts(body, stamp.value)
    fill(r.groups, r.updated_at)
    ok.value = SAVED_NOTE
  } catch (e) {
    err.value = failMessage(e)
  } finally {
    busy.value = false
  }
}
</script>
<template>
  <section class="rounded-2xl border border-line bg-card p-4" data-test="quick-editor">
    <h2 class="font-extrabold">Tezkor tovarlar (kassa tugmalari)</h2>
    <p class="mt-1 text-xs text-mute">Kassir bo‘limni, keyin tovarni bosadi. Tartib shu yerdagidek bo‘ladi. Hamma kassalarga yetib boradi.</p>
    <p v-if="loading" class="mt-3 text-sm text-mute">Yuklanmoqda…</p>
    <p v-else-if="loadErr" class="alert mt-3" role="alert">{{ loadErr }} <button type="button" class="underline" @click="load">Qayta urinish</button></p>
    <template v-else>
      <p v-if="!groups.length" class="mt-3 text-sm text-mute">Hali bo‘lim yo‘q.</p>
      <ul class="mt-3 space-y-3">
        <li v-for="(g, gi) in groups" :key="gkey(g, gi)" class="rounded-xl border border-line p-3" data-test="quick-group">
          <div class="flex flex-wrap items-center gap-2">
            <input v-model="g.name" class="field max-w-xs" maxlength="40" :aria-label="`Bo‘lim nomi ${gi + 1}`" data-test="qg-name" />
            <button type="button" class="btn btn-ghost btn-sm" :disabled="gi === 0" aria-label="Yuqoriga" @click="move(groups, gi, -1)">↑</button>
            <button type="button" class="btn btn-ghost btn-sm" :disabled="gi === groups.length - 1" aria-label="Pastga" @click="move(groups, gi, 1)">↓</button>
            <button type="button" class="btn btn-ghost btn-sm text-danger" data-test="qg-delete" @click="groups.splice(gi, 1)">O‘chirish</button>
          </div>
          <ul class="mt-2 divide-y divide-line">
            <li v-for="(it, ii) in g.items" :key="it.product_id" class="flex items-center gap-2 py-1.5" data-test="qg-item">
              <span class="min-w-0 flex-1 truncate text-sm">{{ it.missing ? 'Tovar topilmadi' : it.name }}<span v-if="!it.active && !it.missing" class="text-mute"> (arxivda)</span></span>
              <button type="button" class="btn btn-ghost btn-sm" :disabled="ii === 0" aria-label="Yuqoriga" @click="move(g.items, ii, -1)">↑</button>
              <button type="button" class="btn btn-ghost btn-sm" :disabled="ii === g.items.length - 1" aria-label="Pastga" @click="move(g.items, ii, 1)">↓</button>
              <button type="button" class="btn btn-ghost btn-sm" aria-label="Olib tashlash" @click="g.items.splice(ii, 1)">✕</button>
            </li>
          </ul>
          <div class="mt-2">
            <ProductPicker :model-value="picking[gkey(g, gi)] ?? null" :input-id="`qp-${gi}`" @update:model-value="(p) => picked(g, gkey(g, gi), p)" />
          </div>
        </li>
      </ul>
      <div class="mt-3 flex flex-wrap gap-2">
        <input v-model="newName" class="field max-w-xs" maxlength="40" placeholder="Yangi bo‘lim nomi" aria-label="Yangi bo‘lim nomi" data-test="qg-new" @keydown.enter.prevent="addGroup" />
        <button type="button" class="btn btn-ghost btn-sm" data-test="qg-add" @click="addGroup">+ Bo‘lim</button>
      </div>
      <button type="button" class="btn btn-primary btn-sm mt-3 gap-2" :disabled="busy" data-test="qg-save" @click="save"><span v-if="busy" class="spinner" aria-hidden="true" />Saqlash</button>
    </template>
    <Notice :ok="ok" :error="err" />
  </section>
</template>
