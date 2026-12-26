<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { uz } from '../i18n/uz'
import { api, ApiError, type SessionRow } from '../lib/api'
import { relativeTime } from '../lib/license'

const props = defineProps<{ shopId: string }>()
const emit = defineEmits<{ (e: 'changed'): void; (e: 'unauthorized'): void }>()
const c = uz.cabinet

const rows = ref<SessionRow[] | null>(null)
const loadErr = ref(false)
const confirmId = ref<string | null>(null)
const busyId = ref<string | null>(null)
const actionErr = ref('')

async function load() {
  loadErr.value = false
  try {
    rows.value = (await api.sessions(props.shopId)).sessions ?? []
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) return emit('unauthorized')
    loadErr.value = true
  }
}
async function revoke(id: string) {
  busyId.value = id
  actionErr.value = ''
  try {
    await api.revoke(props.shopId, id)
    confirmId.value = null
    await load()
    emit('changed')
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) return emit('unauthorized')
    actionErr.value = c.revokeFail
  } finally {
    busyId.value = null
  }
}
onMounted(load)
</script>
<template>
  <div class="border-t border-line pt-3">
    <div v-if="rows === null && !loadErr" class="space-y-2" :aria-label="c.loading" role="status">
      <div class="h-14 animate-pulse rounded-xl bg-line/60" /><div class="h-14 animate-pulse rounded-xl bg-line/60" />
    </div>
    <div v-else-if="loadErr" class="flex flex-wrap items-center gap-3">
      <p class="text-sm font-semibold text-danger" role="alert">{{ c.devicesError }}</p>
      <button type="button" class="btn btn-ghost btn-sm" @click="load">{{ c.retry }}</button>
    </div>
    <p v-else-if="rows && rows.length === 0" class="py-2 text-sm text-mute">{{ c.devicesNone }}</p>
    <ul v-else class="divide-y divide-line">
      <li v-for="r in rows" :key="r.id" class="py-3">
        <div class="flex flex-wrap items-start justify-between gap-x-3 gap-y-2">
          <div class="min-w-0 flex-1">
            <p class="flex flex-wrap items-center gap-2 font-bold">
              <span class="break-words">{{ r.device_name || c.kind[r.kind] }}</span>
              <span class="rounded-md bg-line/70 px-2 py-0.5 text-xs font-bold text-ink">{{ c.kind[r.kind] ?? c.kind.unknown }}</span>
              <span v-if="r.current" class="rounded-md bg-brand-soft px-2 py-0.5 text-xs font-bold text-brand-ink">{{ c.current }}</span>
            </p>
            <p class="mt-1 text-sm text-mute">{{ c.lastSeen }}: {{ relativeTime(r.last_seen) }}</p>
            <p class="num break-words text-sm text-mute">{{ c.via }}: {{ r.via }} · {{ c.ip }} {{ r.ip_masked }}</p>
          </div>
          <button v-if="!r.current && confirmId !== r.id" type="button" class="btn btn-ghost btn-sm" @click="confirmId = r.id; actionErr = ''">{{ c.revoke }}</button>
        </div>
        <div v-if="confirmId === r.id" class="mt-3 rounded-xl bg-danger-soft p-3" role="group" :aria-label="c.revokeAsk">
          <p class="text-sm font-semibold text-danger">{{ c.revokeAsk }}</p>
          <div class="mt-2 flex flex-wrap gap-2">
            <button type="button" class="btn btn-sm gap-2 bg-danger text-canvas" :disabled="busyId === r.id" @click="revoke(r.id)"><span v-if="busyId === r.id" class="spinner" aria-hidden="true" />{{ c.revokeYes }}</button>
            <button type="button" class="btn btn-ghost btn-sm" :disabled="busyId === r.id" @click="confirmId = null">{{ c.revokeNo }}</button>
          </div>
          <p v-if="actionErr" class="mt-2 text-sm font-semibold text-danger" role="alert">{{ actionErr }}</p>
        </div>
      </li>
    </ul>
  </div>
</template>
