<script setup lang="ts">
defineProps<{ title: string; lead: string }>()
</script>
<template>
  <section class="wrap grid justify-items-center py-10 sm:py-16">
    <div class="w-full max-w-md">
      <div class="rounded-t-2xl border border-b-0 border-line bg-card p-6 sm:p-8">
        <h1 class="text-3xl font-extrabold tracking-tight">{{ title }}</h1>
        <p class="mt-2 text-mute">{{ lead }}</p>
        <div class="mt-6"><slot /></div>
      </div>
      <div class="tape-edge" aria-hidden="true" />
      <div class="mt-6 text-center text-sm text-mute"><slot name="foot" /></div>
    </div>
  </section>
</template>
