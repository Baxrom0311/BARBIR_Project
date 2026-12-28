<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { bo, currentShop, shell, type Subscription } from '../../lib/backoffice'
import { licenseBadge } from '../../lib/license'
import { formatDate } from '../../lib/format'

// Placeholder until billing ships: if the server has GET /web/shops/{shop}/subscription it is shown, otherwise the
// license state from /me and "Tez orada".
const sub = ref<Subscription | null>(null)
const checked = ref(false)
onMounted(async () => {
  try {
    sub.value = await bo(shell.shopId).subscription()
  } catch {
    sub.value = null
  } finally {
    checked.value = true
  }
})
const shop = computed(() => currentShop())
const badge = computed(() => (shop.value ? licenseBadge(shop.value.license) : null))
</script>
<template>
  <div>
    <h1 class="text-2xl font-extrabold tracking-tight sm:text-3xl">Obuna</h1>
    <div v-if="shop" class="mt-4 rounded-2xl border border-line bg-card p-5">
      <p class="text-sm font-semibold text-mute">Joriy holat</p>
      <p class="mt-1 text-xl font-extrabold" data-test="license">{{ badge?.text }}</p>
      <p v-if="shop.license.expires_at" class="num mt-1 text-sm text-mute">Amal qilish muddati: {{ formatDate(shop.license.expires_at) }}</p>
      <p class="num mt-1 text-sm text-mute">Qurilmalar: {{ shop.devices.active }}/{{ shop.devices.limit }}</p>
    </div>
    <div v-if="checked && sub" class="mt-4 rounded-2xl border border-line bg-card p-5" data-test="subscription">
      <p class="font-extrabold">Tarif: {{ sub.plan ?? '—' }}</p>
      <p v-if="sub.state" class="text-sm text-mute">Holat: {{ sub.state }}</p>
      <p v-if="sub.expires_at" class="num text-sm text-mute">Muddati: {{ formatDate(sub.expires_at) }}</p>
    </div>
    <div v-else-if="checked" class="mt-4 rounded-2xl border border-dashed border-line p-6" data-test="soon">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <p class="text-lg font-extrabold">Tarif tanlash va to‘lov</p>
        <span class="rounded-full bg-line/70 px-3 py-1 text-sm font-bold">Tez orada</span>
      </div>
      <p class="mt-2 text-sm text-mute">Pullik tariflar va onlayn to‘lov tez orada shu yerda bo‘ladi. Hozir asosiy POS bepul ishlaydi.</p>
    </div>
  </div>
</template>
