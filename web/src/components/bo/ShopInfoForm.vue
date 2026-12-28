<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import { bo, failMessage, SAVED_NOTE, shell, type ShopSettingValues } from '../../lib/backoffice'
import Notice from './Notice.vue'

// Shop and receipt details shared by every kassa of the shop (shop_settings event). Only the fields that changed are
// sent, so a kassa's offline change of another field is kept. Printer, paper width and copies are set on each kassa.
const KEYS: (keyof ShopSettingValues)[] = ['store_name', 'store_phone', 'receipt_address', 'receipt_tagline', 'receipt_footer']
const MAX: Record<keyof ShopSettingValues, number> = { store_name: 80, store_phone: 32, receipt_address: 60, receipt_tagline: 40, receipt_footer: 60 }
const f = reactive<ShopSettingValues>({ store_name: '', store_phone: '', receipt_address: '', receipt_tagline: '', receipt_footer: '' })
const saved = ref<ShopSettingValues | null>(null)
const loading = ref(true)
const loadErr = ref('')
const busy = ref(false)
const ok = ref('')
const err = ref('')

function fill(v: ShopSettingValues) {
  saved.value = { ...v }
  Object.assign(f, v)
}
async function load() {
  loading.value = true
  loadErr.value = ''
  try {
    fill((await bo(shell.shopId).settings()).settings)
  } catch (e) {
    loadErr.value = failMessage(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)

async function save() {
  ok.value = ''
  err.value = ''
  const changed: Partial<ShopSettingValues> = {}
  for (const k of KEYS) {
    const v = f[k].trim()
    if (v.length > MAX[k]) { err.value = `Matn juda uzun (${MAX[k]} belgigacha).`; return }
    if (v !== (saved.value?.[k] ?? '')) changed[k] = v
  }
  if (changed.store_name !== undefined && changed.store_name.length < 2) { err.value = 'Do‘kon nomini kiriting (kamida 2 belgi).'; return }
  if (changed.store_phone) {
    const d = changed.store_phone.replace(/\D/g, '')
    if (!(d.length === 9 || (d.length === 12 && d.startsWith('998')))) { err.value = 'Telefon raqam noto‘g‘ri. Format: +998 71 200 00 00.'; return }
  }
  if (!Object.keys(changed).length) { ok.value = 'O‘zgarish yo‘q.'; return }
  busy.value = true
  try {
    fill((await bo(shell.shopId).putSettings(changed)).settings)
    ok.value = SAVED_NOTE
  } catch (e) {
    err.value = failMessage(e)
  } finally {
    busy.value = false
  }
}
</script>
<template>
  <form class="rounded-2xl border border-line bg-card p-4" novalidate data-test="shop-form" @submit.prevent="save">
    <h2 class="font-extrabold">Do‘kon va chek ma’lumotlari</h2>
    <p class="mt-1 text-xs text-mute">Hamma kassalarda chekda chiqadi. Printer, qog‘oz kengligi va nusxa soni har kassada alohida sozlanadi.</p>
    <p v-if="loading" class="mt-3 text-sm text-mute">Yuklanmoqda…</p>
    <p v-else-if="loadErr" class="alert mt-3" role="alert">{{ loadErr }} <button type="button" class="underline" @click="load">Qayta urinish</button></p>
    <div v-else class="mt-3 grid gap-3 sm:grid-cols-2">
      <div><label for="sf-name" class="label">Do‘kon nomi</label><input id="sf-name" v-model="f.store_name" class="field" maxlength="80" data-test="sf-name" /></div>
      <div><label for="sf-phone" class="label">Do‘kon telefoni (chekda)</label><input id="sf-phone" v-model="f.store_phone" class="field num" inputmode="tel" placeholder="+998 71 200 00 00" data-test="sf-phone" /></div>
      <div class="sm:col-span-2"><label for="sf-addr" class="label">Manzil</label><input id="sf-addr" v-model="f.receipt_address" class="field" maxlength="60" data-test="sf-address" /></div>
      <div><label for="sf-head" class="label">Chek sarlavhasi (nom ostida)</label><input id="sf-head" v-model="f.receipt_tagline" class="field" maxlength="40" data-test="sf-header" /></div>
      <div><label for="sf-foot" class="label">Chek oxiridagi matn</label><input id="sf-foot" v-model="f.receipt_footer" class="field" maxlength="60" placeholder="Xaridingiz uchun rahmat!" data-test="sf-footer" /></div>
    </div>
    <button v-if="!loading && !loadErr" type="submit" class="btn btn-primary btn-sm mt-3 gap-2" :disabled="busy" data-test="sf-save"><span v-if="busy" class="spinner" aria-hidden="true" />Saqlash</button>
    <Notice :ok="ok" :error="err" />
  </form>
</template>
