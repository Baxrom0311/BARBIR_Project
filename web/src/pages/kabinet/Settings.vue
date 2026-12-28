<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import { bo, failMessage, SAVED_NOTE, shell, type Modules } from '../../lib/backoffice'
import StateBox from '../../components/bo/StateBox.vue'
import Notice from '../../components/bo/Notice.vue'
import ShopInfoForm from '../../components/bo/ShopInfoForm.vue'
import QuickProductsEditor from '../../components/bo/QuickProductsEditor.vue'

// Business type and modules (same profile the kassas apply through the business_modules event).
const TYPES: Record<string, string> = { grocery: 'Oziq-ovqat va ichimlik', cafe: 'Kafe / restoran', fastfood: 'Fast-food', clothing: 'Kiyim / poyabzal', building: 'Qurilish / xo‘jalik' }
const MODS: Record<string, [string, string]> = {
  pack_units: ['Blok / dona', 'Qadoq shtrix-kodi va blok narxi'],
  weighed: ['Tarozi tovarlari', 'Kg, litr, metr; vazn shtrix-kodi'],
  marking: ['Markirovka (Asl Belgisi)', 'DataMatrix, qayta sotishni bloklash'],
  nasiya: ['Nasiya', 'Mijoz qarzi va to‘lovlari'],
  suppliers_debt: ['Ta’minotchi qarzi', 'Qarz, to‘lov, muddat'],
  reorder: ['Buyurtma ro‘yxati', 'Minimal / maksimal qoldiq'],
  price_tags: ['Narx teglari', 'Teg chop etish'],
  expiry: ['Yaroqlilik muddati', 'Partiya muddati va ogohlantirish'],
  variants: ['Variantlar', 'O‘lcham / rang'],
  exchange: ['Almashtirish', 'Vozvrat + yangi sotuv'],
  seasonal_discounts: ['Mavsumiy chegirma', 'Kolleksiya bo‘yicha'],
  wholesale: ['Ulgurji narx', 'Narx guruhlari'],
  delivery: ['Yetkazib berish', 'Manzil va holat'],
  tables: ['Stollar', 'Ochiq hisob'],
  kitchen: ['Oshxona', 'Printer / ekran'],
  modifiers: ['Qo‘shimchalar', 'Menyu modifikatorlari'],
  recipes: ['Retseptlar', 'Xomashyo hisobdan chiqishi'],
  waiter: ['Ofitsiant', 'Xizmat haqi'],
  serials: ['Seriya raqami', 'IMEI, kafolat'],
}
const data = ref<Modules | null>(null)
const loading = ref(true)
const error = ref('')
const form = reactive({ business_type: 'grocery', modules: {} as Record<string, boolean> })
const busy = ref(false)
const ok = ref('')
const err = ref('')

function fill(m: Modules) {
  data.value = m
  form.business_type = m.business_type
  const on: Record<string, boolean> = {}
  for (const d of m.registry) on[d.code] = m.effective.includes(d.code)
  form.modules = on
}
async function load() {
  loading.value = true
  error.value = ''
  try {
    fill(await bo(shell.shopId).modules())
  } catch (e) {
    error.value = failMessage(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)

function applyDefaults() {
  const def = data.value?.defaults[form.business_type] ?? []
  for (const d of data.value?.registry ?? []) if (d.kind !== 'soon') form.modules[d.code] = def.includes(d.code)
}
const groups = computed(() => {
  const reg = data.value?.registry ?? []
  return [
    { title: 'Asosiy modullar', items: reg.filter((d) => d.kind === 'general') },
    { title: 'Kafe modullari', items: reg.filter((d) => d.kind === 'cafe') },
    { title: 'Tez orada', items: reg.filter((d) => d.kind === 'soon') },
  ].filter((g) => g.items.length)
})

async function save() {
  ok.value = ''
  err.value = ''
  busy.value = true
  try {
    const modules: Record<string, boolean> = {}
    for (const d of data.value?.registry ?? []) if (d.kind !== 'soon') modules[d.code] = !!form.modules[d.code]
    fill(await bo(shell.shopId).putModules({ business_type: form.business_type, modules }))
    ok.value = SAVED_NOTE
  } catch (e) {
    err.value = failMessage(e)
  } finally {
    busy.value = false
  }
}
</script>
<template>
  <div>
    <h1 class="text-2xl font-extrabold tracking-tight sm:text-3xl">Sozlamalar</h1>
    <div class="mt-4 space-y-4">
      <ShopInfoForm />
      <QuickProductsEditor />
    </div>
    <h2 class="mt-8 text-xl font-extrabold">Biznes turi va modullar</h2>
    <p class="mt-1 text-sm text-mute">Biznes turi va modullar kassa, telefon va vebdagi ekranlarni belgilaydi. Modul o‘chirilsa, ma’lumot o‘chmaydi — faqat yashiriladi.</p>
    <div class="mt-4">
      <StateBox :loading="loading" :error="error" @retry="load">
        <form v-if="data" class="space-y-4" novalidate data-test="modules-form" @submit.prevent="save">
          <div class="rounded-2xl border border-line bg-card p-4">
            <label for="bt" class="label">Biznes turi</label>
            <div class="flex flex-wrap gap-2">
              <select id="bt" v-model="form.business_type" class="field max-w-xs" data-test="biz-type">
                <option v-for="(label, code) in TYPES" :key="code" :value="code">{{ label }}</option>
              </select>
              <button type="button" class="btn btn-ghost btn-sm" @click="applyDefaults">Shu tur uchun standart modullar</button>
            </div>
            <p v-if="!data.configured" class="mt-2 text-sm text-mute">Hali saqlanmagan: hamma tayyor modullar yoqilgan.</p>
          </div>
          <div v-for="g in groups" :key="g.title" class="rounded-2xl border border-line bg-card p-4">
            <h2 class="font-extrabold">{{ g.title }}</h2>
            <ul class="mt-2 grid gap-2 sm:grid-cols-2">
              <li v-for="d in g.items" :key="d.code">
                <label class="flex min-h-[48px] items-start gap-3 rounded-xl border border-line p-3" :class="d.kind === 'soon' ? 'opacity-60' : ''">
                  <input v-model="form.modules[d.code]" type="checkbox" class="mt-0.5 h-5 w-5" :disabled="d.kind === 'soon'" :data-test="`mod-${d.code}`" />
                  <span><span class="block font-semibold">{{ MODS[d.code]?.[0] ?? d.code }}</span><span class="block text-xs text-mute">{{ MODS[d.code]?.[1] ?? '' }}</span></span>
                </label>
              </li>
            </ul>
          </div>
          <button type="submit" class="btn btn-primary btn-sm gap-2" :disabled="busy" data-test="modules-save"><span v-if="busy" class="spinner" aria-hidden="true" />Saqlash</button>
          <Notice :ok="ok" :error="err" />
        </form>
      </StateBox>
    </div>
  </div>
</template>
