<script setup lang="ts">
defineProps<{ label: string; value: string | number; hint?: string; tone?: 'ok' | 'warn' | 'bad' | 'none'; to?: string }>()
</script>

<template>
  <component :is="to ? 'RouterLink' : 'div'" :to="to" class="card block hover:border-ink/30">
    <div class="text-xs font-bold uppercase tracking-wide text-mute">{{ label }}</div>
    <div
      class="tnum mt-1 text-3xl font-extrabold"
      :class="{ 'text-danger': tone === 'bad', 'text-warn': tone === 'warn', 'text-ok': tone === 'ok' }"
    >{{ value }}</div>
    <div v-if="hint" class="mt-1 text-xs text-mute">{{ hint }}</div>
  </component>
</template>
