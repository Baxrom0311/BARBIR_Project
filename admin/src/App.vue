<script setup lang="ts">
import { computed } from 'vue'
import { useRoute } from 'vue-router'
import AppShell from './components/AppShell.vue'
import { ready } from './lib/session'

const route = useRoute()
const shell = computed(() => !route.meta.public && ready())
</script>

<template>
  <AppShell v-if="shell"><RouterView /></AppShell>
  <RouterView v-else />
</template>
