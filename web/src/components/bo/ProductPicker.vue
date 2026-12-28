<script setup lang="ts">
import { ref, watch } from 'vue'
import { bo, shell, type Product } from '../../lib/backoffice'
import { formatStock } from '../../lib/format'

// Search-as-you-type product chooser (name, barcode or SKU).
const props = defineProps<{ modelValue: Product | null; inputId: string }>()
const emit = defineEmits<{ (e: 'update:modelValue', p: Product | null): void }>()
const q = ref('')
const hits = ref<Product[]>([])
const busy = ref(false)
let timer: ReturnType<typeof setTimeout> | undefined

watch(q, (v) => {
  clearTimeout(timer)
  if (v.trim().length < 2) { hits.value = []; return }
  timer = setTimeout(async () => {
    busy.value = true
    try {
      hits.value = (await bo(shell.shopId).products({ q: v.trim(), limit: 8 })).products
    } catch {
      hits.value = []
    } finally {
      busy.value = false
    }
  }, 250)
})
function pick(p: Product) {
  emit('update:modelValue', p)
  q.value = ''
  hits.value = []
}
</script>
<template>
  <div>
    <div v-if="props.modelValue" class="flex items-center justify-between gap-3 rounded-xl border border-brand bg-brand-soft/40 px-4 py-2">
      <div class="min-w-0">
        <p class="truncate font-bold" data-test="picked">{{ props.modelValue.name }}</p>
        <p class="num text-xs text-mute">{{ props.modelValue.barcode }} · {{ formatStock(props.modelValue.stock_qty, props.modelValue.pack_qty, props.modelValue.unit).main }}</p>
      </div>
      <button type="button" class="btn btn-ghost btn-sm" @click="emit('update:modelValue', null)">Boshqa</button>
    </div>
    <div v-else class="relative">
      <input :id="inputId" v-model="q" type="search" class="field" placeholder="Tovar nomi yoki shtrix-kodi" autocomplete="off" data-test="picker" />
      <ul v-if="hits.length" class="absolute z-20 mt-1 max-h-72 w-full overflow-y-auto rounded-xl border border-line bg-card shadow-lg" role="listbox">
        <li v-for="p in hits" :key="p.id" role="option" :aria-selected="false">
          <button type="button" class="block w-full px-4 py-2 text-left hover:bg-line/40" data-test="hit" @click="pick(p)">
            <span class="font-semibold">{{ p.name }}</span>
            <span class="num block text-xs text-mute">{{ p.barcode }} · {{ formatStock(p.stock_qty, p.pack_qty, p.unit).main }}</span>
          </button>
        </li>
      </ul>
      <p v-else-if="busy" class="mt-1 text-xs text-mute">Qidirilmoqda…</p>
    </div>
  </div>
</template>
