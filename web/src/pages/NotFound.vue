<script setup lang="ts">
import { useHead } from '@unhead/vue'
import { uz } from '../i18n/uz'
useHead({ title: `${uz.notFound.title} — ${uz.brand}`, meta: [{ name: 'robots', content: 'noindex' }] })
</script>
<template>
  <section class="wrap grid min-h-[60vh] content-center py-16">
    <p class="num font-mono text-6xl font-extrabold text-brand-ink">404</p>
    <h1 class="mt-4 text-3xl font-extrabold tracking-tight">{{ uz.notFound.title }}</h1>
    <p class="mt-2 text-mute">{{ uz.notFound.text }}</p>
    <RouterLink to="/" class="btn btn-primary mt-8 w-fit">{{ uz.notFound.back }}</RouterLink>
  </section>
</template>
