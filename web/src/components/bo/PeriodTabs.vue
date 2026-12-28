<script setup lang="ts">
// Period switch used by the dashboard and the receipt list (server ?period= values).
const props = defineProps<{ modelValue: string; options?: { value: string; label: string }[] }>()
const emit = defineEmits<{ (e: 'update:modelValue', v: string): void }>()
const opts = props.options ?? [
  { value: 'today', label: 'Bugun' },
  { value: 'yesterday', label: 'Kecha' },
  { value: '7d', label: '7 kun' },
  { value: '30d', label: '30 kun' },
  { value: 'month', label: 'Shu oy' },
]
</script>
<template>
  <div class="flex gap-1 overflow-x-auto rounded-xl border border-line bg-card p-1" role="tablist" aria-label="Davr">
    <button
      v-for="o in opts" :key="o.value" type="button" role="tab" :aria-selected="modelValue === o.value"
      class="min-h-[40px] whitespace-nowrap rounded-lg px-3 text-sm font-bold"
      :class="modelValue === o.value ? 'bg-brand text-[#04130d]' : 'text-mute hover:text-ink'"
      @click="emit('update:modelValue', o.value)"
    >{{ o.label }}</button>
  </div>
</template>
