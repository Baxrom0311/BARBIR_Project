<script setup lang="ts">
// Loading skeleton / error with retry / empty note for a back-office panel.
defineProps<{ loading?: boolean; error?: string; empty?: boolean; emptyText?: string; rows?: number }>()
defineEmits<{ (e: 'retry'): void }>()
</script>
<template>
  <div v-if="loading" class="space-y-2" role="status" aria-label="Yuklanmoqda">
    <div v-for="i in rows ?? 3" :key="i" class="h-14 animate-pulse rounded-xl bg-line/60" />
  </div>
  <div v-else-if="error" class="rounded-2xl border border-line bg-card p-5">
    <p class="font-semibold text-danger" role="alert">{{ error }}</p>
    <button type="button" class="btn btn-ghost btn-sm mt-3" @click="$emit('retry')">Qayta urinish</button>
  </div>
  <p v-else-if="empty" class="rounded-2xl border border-dashed border-line bg-card p-6 text-center text-mute" data-test="empty">{{ emptyText ?? 'Hozircha hech narsa yo‘q.' }}</p>
  <slot v-else />
</template>
