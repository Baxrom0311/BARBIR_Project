<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { bo, failMessage, SAVED_NOTE, shell, type Product, type ProductInput } from '../../lib/backoffice'
import { formatDateTime, formatSom, formatStock, isMeasured, parseIntInput } from '../../lib/format'
import StateBox from '../../components/bo/StateBox.vue'
import Notice from '../../components/bo/Notice.vue'

// One product: create (/kabinet/tovar) or edit (/kabinet/tovar?id=...). Saving sends a product_upsert with a newer updated_at;
// stock is never typed in: it changes only by +N / -N corrections (here), intakes and sales.
const route = useRoute()
const router = useRouter()
const isNew = computed(() => !route.query.id)
const product = ref<Product | null>(null)
const loading = ref(!isNew.value)
const loadErr = ref('')
const saving = ref(false)
const ok = ref('')
const err = ref('')
const costMode = ref<'dona' | 'blok'>('dona')
const confirmArchive = ref(false)

const f = reactive({
  name: '', barcode: '', pack_barcode: '', category: '', sku: '', unit: 'dona', pack_qty: '1',
  sale_price: '', pack_sale_price: '', cost: '', min_stock_qty: '0', min_qty: '0', max_qty: '0', is_marked: false,
  mxik: '', package_code: '', vat: '',
})
const measured = computed(() => isMeasured(f.unit))
const unitWord = computed(() => (measured.value ? f.unit : 'dona'))

function fill(p: Product) {
  product.value = p
  Object.assign(f, {
    name: p.name, barcode: p.barcode, pack_barcode: p.pack_barcode ?? '', category: p.category, sku: p.sku, unit: p.unit || 'dona',
    pack_qty: String(p.pack_qty), sale_price: String(p.sale_price), pack_sale_price: p.pack_sale_price ? String(p.pack_sale_price) : '',
    cost: String(p.cost_price), min_stock_qty: String(p.min_stock_qty), min_qty: String(p.min_qty), max_qty: String(p.max_qty), is_marked: p.is_marked,
    mxik: p.mxik ?? '', package_code: p.package_code ?? '', vat: p.vat_percent === undefined || p.vat_percent === null ? '' : String(p.vat_percent),
  })
  costMode.value = 'dona'
}

async function load() {
  if (isNew.value) return
  loading.value = true
  loadErr.value = ''
  try {
    fill(await bo(shell.shopId).product(String(route.query.id)))
  } catch (e) {
    loadErr.value = failMessage(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)
// the same page is reused when the link changes (another product, or "+ Yangi tovar")
watch(() => route.query.id, (v) => {
  if (v && v !== product.value?.id) load()
  else if (!v && product.value) { product.value = null; Object.assign(f, { name: "", barcode: "", pack_barcode: "", category: "", sku: "", unit: "dona", pack_qty: "1", sale_price: "", pack_sale_price: "", cost: "", min_stock_qty: "0", min_qty: "0", max_qty: "0", is_marked: false, mxik: "", package_code: "", vat: "" }); ok.value = ""; err.value = "" }
})

/** Builds the request body; returns an error message instead when a number is not valid. */
function build(): ProductInput | string {
  const num = (v: string, label: string, allowEmpty = true): number | string => {
    if (allowEmpty && v.trim() === '') return 0
    const n = parseIntInput(v)
    return n === null || n < 0 ? `${label}: butun musbat son kiriting.` : n
  }
  const packQty = measured.value ? 1 : num(f.pack_qty, 'Blokdagi dona soni', false)
  if (typeof packQty === 'string') return packQty
  const fields: Record<string, number | string> = {
    sale_price: num(f.sale_price, 'Sotish narxi'), pack_sale_price: num(f.pack_sale_price, 'Blok narxi'), cost: num(f.cost, 'Kelish narxi'),
    min_stock_qty: num(f.min_stock_qty, 'Kam qoldiq chegarasi'), min_qty: num(f.min_qty, 'Min'), max_qty: num(f.max_qty, 'Max'),
  }
  for (const v of Object.values(fields)) if (typeof v === 'string') return v
  if (!f.name.trim()) return 'Tovar nomini kiriting.'
  // Tax codes (fiscal receipts): sent only when typed or changed; an untouched empty field keeps the kassas' codes.
  const tax: Partial<ProductInput> = {}
  const mxik = f.mxik.trim()
  const pkg = f.package_code.trim()
  if (mxik && !/^\d{17}$/.test(mxik)) return 'MXIK kodi aynan 17 ta raqam bo‘lishi kerak.'
  if (pkg && !/^\d{1,10}$/.test(pkg)) return 'O‘ram kodi faqat raqam (10 tagacha).'
  if (mxik || product.value?.mxik !== undefined) tax.mxik = mxik
  if (pkg || product.value?.package_code !== undefined) tax.package_code = pkg
  if (f.vat.trim() !== '') {
    const v = parseIntInput(f.vat)
    if (v === null || v < 0 || v > 100) return 'QQS 0 dan 100 gacha bo‘lsin.'
    tax.vat_percent = v
  }
  let cost = fields.cost as number
  if (costMode.value === 'blok' && !measured.value && (packQty as number) > 1) cost = Math.round(cost / (packQty as number))
  return {
    name: f.name.trim(), barcode: f.barcode.trim(), pack_barcode: measured.value ? '' : f.pack_barcode.trim(), category: f.category.trim(),
    sku: f.sku.trim(), unit: f.unit, pack_qty: packQty as number, sale_price: fields.sale_price as number,
    pack_sale_price: measured.value ? 0 : (fields.pack_sale_price as number), cost_price: cost,
    min_stock_qty: fields.min_stock_qty as number, min_qty: fields.min_qty as number, max_qty: fields.max_qty as number,
    is_marked: f.is_marked, expected_updated_at: product.value?.updated_at, ...tax,
  }
}

async function save(extra: Partial<ProductInput> = {}) {
  ok.value = ''
  err.value = ''
  const body = build()
  if (typeof body === 'string') { err.value = body; return }
  saving.value = true
  try {
    const api = bo(shell.shopId)
    if (isNew.value) {
      const r = await api.createProduct({ ...body, ...extra })
      ok.value = SAVED_NOTE
      router.replace({ path: '/kabinet/tovar', query: { id: r.product.id } })
      fill(r.product)
    } else {
      const r = await api.updateProduct(product.value!.id, { ...body, is_active: product.value!.is_active, ...extra })
      fill(r.product)
      ok.value = SAVED_NOTE
    }
    confirmArchive.value = false
  } catch (e) {
    err.value = failMessage(e)
  } finally {
    saving.value = false
  }
}

// --- stock correction ---
const adj = reactive({ sign: 1 as 1 | -1, qty: '', reason: 'Inventarizatsiya farqi' })
const reasons = ['Inventarizatsiya farqi', 'Topildi', 'Yo‘qoldi', 'Xato kiritilgan', 'Boshqa']
const adjBusy = ref(false)
const adjOk = ref('')
const adjErr = ref('')
async function adjust() {
  adjOk.value = ''
  adjErr.value = ''
  const n = parseIntInput(adj.qty)
  if (n === null || n <= 0) { adjErr.value = 'Miqdorni kiriting (musbat butun son).'; return }
  if (!adj.reason.trim()) { adjErr.value = 'Sababini yozing.'; return }
  adjBusy.value = true
  try {
    const r = await bo(shell.shopId).adjustStock(product.value!.id, adj.sign * n, adj.reason.trim())
    product.value = r.product
    adj.qty = ''
    adjOk.value = SAVED_NOTE
  } catch (e) {
    adjErr.value = failMessage(e)
  } finally {
    adjBusy.value = false
  }
}
const stock = computed(() => (product.value ? formatStock(product.value.stock_qty, product.value.pack_qty, product.value.unit) : null))
</script>
<template>
  <div>
    <RouterLink to="/kabinet/tovarlar" class="text-sm font-semibold text-mute hover:text-ink">← Tovarlar</RouterLink>
    <h1 class="mt-2 text-2xl font-extrabold tracking-tight sm:text-3xl">{{ isNew ? 'Yangi tovar' : (product?.name ?? 'Tovar') }}</h1>
    <div class="mt-4">
      <StateBox :loading="loading" :error="loadErr" @retry="load">
        <div class="grid gap-4 lg:grid-cols-3">
          <form class="rounded-2xl border border-line bg-card p-4 lg:col-span-2" novalidate data-test="product-form" @submit.prevent="save()">
            <p v-if="product && !product.is_active" class="mb-3 rounded-xl bg-warn-soft px-4 py-3 text-sm font-semibold text-warn">Bu tovar arxivda: kassada sotilmaydi.</p>
            <div class="grid gap-3 sm:grid-cols-2">
              <div class="sm:col-span-2"><label for="p-name" class="label">Nomi</label><input id="p-name" v-model="f.name" class="field" required data-test="name" /></div>
              <div><label for="p-bc" class="label">Shtrix-kod</label><input id="p-bc" v-model="f.barcode" class="field num" :placeholder="isNew ? 'Bo‘sh qolsa, avtomatik' : ''" data-test="barcode" /></div>
              <div><label for="p-cat" class="label">Kategoriya</label><input id="p-cat" v-model="f.category" class="field" /></div>
              <div><label for="p-unit" class="label">O‘lchov birligi</label>
                <select id="p-unit" v-model="f.unit" class="field" data-test="unit">
                  <option value="dona">dona</option><option value="kg">kg (tarozi)</option><option value="litr">litr</option><option value="metr">metr</option>
                </select>
              </div>
              <div><label for="p-sku" class="label">SKU (kassada tez terish)</label><input id="p-sku" v-model="f.sku" class="field num" /></div>
              <template v-if="!measured">
                <div><label for="p-pq" class="label">Blokdagi dona soni</label><input id="p-pq" v-model="f.pack_qty" class="field num" inputmode="numeric" data-test="pack-qty" /></div>
                <div><label for="p-pbc" class="label">Blok shtrix-kodi</label><input id="p-pbc" v-model="f.pack_barcode" class="field num" /></div>
              </template>
              <div><label for="p-sale" class="label">Sotish narxi (1 {{ unitWord }}, so‘m)</label><input id="p-sale" v-model="f.sale_price" class="field num" inputmode="numeric" data-test="sale-price" /></div>
              <div v-if="!measured"><label for="p-psale" class="label">Blok sotish narxi (ixtiyoriy)</label><input id="p-psale" v-model="f.pack_sale_price" class="field num" inputmode="numeric" /></div>
              <div class="sm:col-span-2">
                <span class="label">Kelish narxi</span>
                <div class="flex flex-wrap items-center gap-2">
                  <input id="p-cost" v-model="f.cost" class="field num max-w-[14rem]" inputmode="numeric" aria-label="Kelish narxi" data-test="cost" />
                  <div v-if="!measured" class="flex gap-1 rounded-xl border border-line p-1" role="radiogroup" aria-label="Kelish narxi nimaga">
                    <button type="button" role="radio" :aria-checked="costMode === 'dona'" class="min-h-[40px] rounded-lg px-3 text-sm font-bold" :class="costMode === 'dona' ? 'bg-brand text-[#04130d]' : 'text-mute'" @click="costMode = 'dona'">1 dona</button>
                    <button type="button" role="radio" :aria-checked="costMode === 'blok'" class="min-h-[40px] rounded-lg px-3 text-sm font-bold" :class="costMode === 'blok' ? 'bg-brand text-[#04130d]' : 'text-mute'" @click="costMode = 'blok'">1 blok</button>
                  </div>
                </div>
                <p class="mt-1 text-xs text-mute">0 yoki bo‘sh — avvalgi kelish narxi saqlanadi. Blok narxi dona narxiga bo‘lib yoziladi.</p>
              </div>
              <div><label for="p-minst" class="label">Kam qoldiq chegarasi ({{ measured ? 'gramm' : 'dona' }})</label><input id="p-minst" v-model="f.min_stock_qty" class="field num" inputmode="numeric" /></div>
              <div class="grid grid-cols-2 gap-3">
                <div><label for="p-min" class="label">Buyurtma: min</label><input id="p-min" v-model="f.min_qty" class="field num" inputmode="numeric" /></div>
                <div><label for="p-max" class="label">max</label><input id="p-max" v-model="f.max_qty" class="field num" inputmode="numeric" /></div>
              </div>
              <label class="flex min-h-[44px] items-center gap-3 sm:col-span-2"><input v-model="f.is_marked" type="checkbox" class="h-5 w-5" /> Markirovkali (Asl Belgisi, DataMatrix)</label>
              <fieldset class="grid gap-3 sm:col-span-2 sm:grid-cols-3">
                <legend class="label">Soliq (fiskal chek uchun, ixtiyoriy)</legend>
                <div><label for="p-mxik" class="label">MXIK kodi</label><input id="p-mxik" v-model="f.mxik" class="field num" inputmode="numeric" maxlength="17" placeholder="17 ta raqam" data-test="mxik" /></div>
                <div><label for="p-pkg" class="label">O‘ram kodi</label><input id="p-pkg" v-model="f.package_code" class="field num" inputmode="numeric" maxlength="10" data-test="package-code" /></div>
                <div><label for="p-vat" class="label">QQS, %</label><input id="p-vat" v-model="f.vat" class="field num" inputmode="numeric" placeholder="12" data-test="vat" /></div>
              </fieldset>
            </div>
            <div class="mt-4 flex flex-wrap gap-2">
              <button type="submit" class="btn btn-primary btn-sm gap-2" :disabled="saving" data-test="save"><span v-if="saving" class="spinner" aria-hidden="true" />Saqlash</button>
              <template v-if="product">
                <button v-if="product.is_active && !confirmArchive" type="button" class="btn btn-ghost btn-sm" @click="confirmArchive = true">Arxivga olish</button>
                <button v-if="!product.is_active" type="button" class="btn btn-ghost btn-sm" :disabled="saving" @click="save({ is_active: true })">Arxivdan qaytarish</button>
              </template>
            </div>
            <div v-if="confirmArchive" class="mt-3 rounded-xl bg-danger-soft p-3" role="group" aria-label="Arxivga olishni tasdiqlash">
              <p class="text-sm font-semibold text-danger">Tovar arxivga olinsinmi? Kassalarda sotilmay qoladi, tarix saqlanadi.</p>
              <div class="mt-2 flex flex-wrap gap-2">
                <button type="button" class="btn btn-sm bg-danger text-canvas" :disabled="saving" @click="save({ is_active: false })">Ha, arxivga</button>
                <button type="button" class="btn btn-ghost btn-sm" @click="confirmArchive = false">Bekor qilish</button>
              </div>
            </div>
            <Notice :ok="ok" :error="err" />
          </form>

          <div v-if="product" class="space-y-4">
            <div class="rounded-2xl border border-line bg-card p-4">
              <p class="text-sm font-semibold text-mute">Qoldiq</p>
              <p class="num mt-1 text-2xl font-extrabold" data-test="stock">{{ stock?.main }}</p>
              <p class="num text-sm text-mute">{{ stock?.total }}</p>
              <p class="num mt-2 text-sm text-mute">Sotish: {{ formatSom(product.sale_price) }} · Kelish: {{ formatSom(product.cost_price) }}</p>
              <p v-if="product.expiry_date" class="mt-1 text-sm" :class="(product.expiry_days ?? 99) <= 7 ? 'text-warn font-semibold' : 'text-mute'">Yaroqlilik: {{ product.expiry_date }} ({{ product.expiry_days }} kun)</p>
              <p class="mt-2 text-xs text-mute">Oxirgi o‘zgarish: {{ formatDateTime(product.updated_at) }}</p>
            </div>
            <form v-if="product.is_active" class="rounded-2xl border border-line bg-card p-4" novalidate data-test="adjust-form" @submit.prevent="adjust">
              <h2 class="font-extrabold">Qoldiqni tuzatish</h2>
              <p class="mt-1 text-xs text-mute">Faqat farqni yozing: “+3 topildi” yoki “−2 yo‘qoldi”. Oflayn kassa sotgan bo‘lsa ham hisob to‘g‘ri qoladi.</p>
              <div class="mt-3 flex gap-2">
                <div class="flex gap-1 rounded-xl border border-line p-1" role="radiogroup" aria-label="Qo‘shish yoki ayirish">
                  <button type="button" role="radio" :aria-checked="adj.sign === 1" class="min-h-[40px] w-11 rounded-lg text-lg font-extrabold" :class="adj.sign === 1 ? 'bg-brand text-[#04130d]' : 'text-mute'" data-test="plus" @click="adj.sign = 1">+</button>
                  <button type="button" role="radio" :aria-checked="adj.sign === -1" class="min-h-[40px] w-11 rounded-lg text-lg font-extrabold" :class="adj.sign === -1 ? 'bg-danger text-canvas' : 'text-mute'" data-test="minus" @click="adj.sign = -1">−</button>
                </div>
                <input v-model="adj.qty" class="field num" inputmode="numeric" :placeholder="product.is_weighed ? 'gramm' : 'dona'" aria-label="Miqdor" data-test="adj-qty" />
              </div>
              <label for="adj-r" class="label mt-3">Sabab</label>
              <select id="adj-r" v-model="adj.reason" class="field">
                <option v-for="r in reasons" :key="r" :value="r">{{ r }}</option>
              </select>
              <button type="submit" class="btn btn-primary btn-sm mt-3 w-full gap-2" :disabled="adjBusy" data-test="adj-save"><span v-if="adjBusy" class="spinner" aria-hidden="true" />Tuzatishni yozish</button>
              <Notice :ok="adjOk" :error="adjErr" />
            </form>
          </div>
        </div>
      </StateBox>
    </div>
  </div>
</template>
