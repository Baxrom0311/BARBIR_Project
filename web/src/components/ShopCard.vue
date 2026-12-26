<script setup lang="ts">
import { computed, ref } from 'vue'
import { uz } from '../i18n/uz'
import type { ShopInfo } from '../lib/api'
import { licenseBadge } from '../lib/license'
import DeviceList from './DeviceList.vue'

const props = defineProps<{ shop: ShopInfo }>()
const emit = defineEmits<{ (e: 'changed'): void; (e: 'unauthorized'): void }>()
const c = uz.cabinet
const open = ref(false)
const badge = computed(() => licenseBadge(props.shop.license))
const toneClass = computed(() => ({
  good: 'bg-brand-soft text-brand-ink',
  warn: 'bg-warn-soft text-warn',
  bad: 'bg-danger-soft text-danger',
  mute: 'bg-line/70 text-ink',
})[badge.value.tone])
const panel = `dev-${props.shop.shop_id}`
</script>
<template>
  <article class="rounded-2xl border border-line bg-card p-5">
    <div class="flex flex-wrap items-start justify-between gap-3">
      <h3 class="min-w-0 break-words text-xl font-extrabold tracking-tight">{{ shop.store_name }}</h3>
      <span class="rounded-full px-3 py-1 text-sm font-bold" :class="toneClass" data-test="badge">{{ badge.text }}</span>
    </div>
    <p class="mt-1 text-sm text-mute">{{ c.devicesUsed }}: <span class="num font-bold text-ink">{{ shop.devices.active }}/{{ shop.devices.limit }}</span></p>
    <button type="button" class="mt-3 flex min-h-[44px] w-full items-center justify-between rounded-xl border border-line px-4 text-left text-[15px] font-bold" :aria-expanded="open" :aria-controls="panel" @click="open = !open">
      {{ c.devicesToggle }}
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" :class="open ? 'rotate-180' : ''"><path d="M6 9l6 6 6-6" /></svg>
    </button>
    <div v-if="open" :id="panel" class="mt-3">
      <DeviceList :shop-id="shop.shop_id" @changed="emit('changed')" @unauthorized="emit('unauthorized')" />
    </div>
  </article>
</template>
