<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import Badge from '../components/Badge.vue'
import { api, errorText, type Alert } from '../lib/api'
import { can } from '../lib/session'
import { ago, dt, RULE_LABEL, SEVERITY_LABEL } from '../lib/format'

const statuses = ['open', 'resolved', 'all'] as const
const status = ref<'open' | 'resolved' | 'all'>('open')
const severity = ref('')
const list = ref<Alert[]>([])
const loading = ref(false)
const error = ref('')
const canAck = computed(() => can('support'))

async function load() {
  loading.value = true
  error.value = ''
  try {
    list.value = (await api.alerts(status.value)).alerts
  } catch (e) {
    error.value = errorText(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)
watch(status, load)

const rows = computed(() => severity.value ? list.value.filter((a) => a.severity === severity.value) : list.value)

async function ack(a: Alert) {
  try {
    const upd = await api.ackAlert(a.id)
    Object.assign(a, upd)
  } catch (e) {
    error.value = errorText(e)
  }
}
function tone(a: Alert) {
  if (a.resolved_at) return 'none'
  return a.severity === 'critical' ? 'bad' : a.severity === 'warn' ? 'warn' : 'info'
}
function detail(a: Alert) {
  const d = a.details ?? {}
  return Object.entries(d).slice(0, 4).map(([k, v]) => `${k}: ${typeof v === 'object' ? JSON.stringify(v) : String(v)}`).join(' · ')
}
</script>

<template>
  <div class="space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h1 class="h1">Ogohlantirishlar <span class="tnum text-mute">({{ rows.length }})</span></h1>
      <button class="btn btn-ghost btn-xs" :disabled="loading" @click="load">Yangilash</button>
    </div>
    <div class="flex flex-wrap gap-2" role="group" aria-label="Holat">
      <button v-for="s in statuses" :key="s" class="btn btn-xs" :class="status === s ? 'btn-primary' : 'btn-ghost'" @click="status = s">
        {{ s === 'open' ? 'Ochiq' : s === 'resolved' ? 'Yopilgan' : 'Hammasi' }}
      </button>
      <select v-model="severity" class="field ml-auto max-w-[200px]" aria-label="Darajasi">
        <option value="">Har qanday daraja</option>
        <option value="critical">Jiddiy</option>
        <option value="warn">Ogohlantirish</option>
        <option value="info">Ma'lumot</option>
      </select>
    </div>
    <p v-if="error" class="alert-box" role="alert">{{ error }}</p>
    <div class="card overflow-x-auto p-0">
      <table class="tbl min-w-[820px]">
        <thead><tr><th>Daraja</th><th>Qoida</th><th>Mijoz</th><th>Boshlangan</th><th>Tafsilot</th><th /></tr></thead>
        <tbody>
          <tr v-if="!rows.length"><td colspan="6" class="py-6 text-center text-mute">{{ loading ? 'Yuklanmoqda…' : "Ogohlantirish yo'q." }}</td></tr>
          <tr v-for="a in rows" :key="a.id">
            <td><Badge :tone="tone(a)">{{ SEVERITY_LABEL[a.severity] ?? a.severity }}</Badge></td>
            <td class="font-semibold">{{ RULE_LABEL[a.rule] ?? a.rule }}<div class="font-mono text-xs text-mute">{{ a.device_id }}</div></td>
            <td>
              <RouterLink v-if="a.shop_id" :to="`/mijozlar/${encodeURIComponent(a.shop_id)}`" class="text-brand-ink underline">{{ a.shop_name || a.shop_id }}</RouterLink>
              <span v-else class="text-mute">Server</span>
            </td>
            <td class="whitespace-nowrap">{{ ago(a.first_seen) }}<div class="text-xs text-mute">{{ dt(a.first_seen) }}</div></td>
            <td class="max-w-[280px] text-xs text-mute">{{ detail(a) }}</td>
            <td class="whitespace-nowrap text-right">
              <span v-if="a.acked_at" class="text-xs text-mute">Ko'rdi: {{ a.acked_by }}</span>
              <button v-else-if="canAck && !a.resolved_at" class="btn btn-ghost btn-xs" @click="ack(a)">Ko'rdim</button>
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </div>
</template>
