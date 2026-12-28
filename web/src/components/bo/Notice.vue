<script setup lang="ts">
// Result line under a form: green "saved" or red error, announced to screen readers.
defineProps<{ ok?: string; error?: string }>()
</script>
<template>
  <p v-if="error" class="alert mt-3" role="alert" data-test="error">{{ error }}</p>
  <p v-else-if="ok" class="mt-3 rounded-xl bg-brand-soft px-4 py-3 text-sm font-semibold text-brand-ink" role="status" data-test="ok">{{ ok }}</p>
</template>
