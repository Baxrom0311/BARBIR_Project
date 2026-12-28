<script setup lang="ts">
// Status pill: ok (green), warn (amber), bad (red), info (blue-grey), brand (orange).
defineProps<{ tone?: 'ok' | 'warn' | 'bad' | 'info' | 'brand' | 'none' }>()
</script>

<template>
  <span
    class="inline-flex items-center whitespace-nowrap rounded-full px-2.5 py-0.5 text-xs font-bold"
    :class="{
      'bg-ok-soft text-ok': tone === 'ok',
      'bg-warn-soft text-warn': tone === 'warn',
      'bg-danger-soft text-danger': tone === 'bad',
      'bg-brand-soft text-brand-ink': tone === 'brand',
      'bg-line text-mute': !tone || tone === 'info' || tone === 'none',
    }"
  ><slot /></span>
</template>
