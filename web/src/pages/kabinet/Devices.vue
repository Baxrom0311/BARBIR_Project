<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { bo, failMessage, shell, type Device } from '../../lib/backoffice'
import { relativeTime } from '../../lib/license'
import { formatDateTime, formatNum } from '../../lib/format'
import StateBox from '../../components/bo/StateBox.vue'
import DeviceList from '../../components/DeviceList.vue'

const rows = ref<Device[]>([])
const loading = ref(true)
const error = ref('')
const PRINTER: Record<string, string> = { ok: 'Printer: ishlayapti', offline: 'Printer: ulanmagan', paper_out: 'Printer: qog‘oz tugagan', error: 'Printer: xato', unknown: 'Printer: noma’lum' }

async function load() {
  loading.value = true
  error.value = ''
  try {
    rows.value = (await bo(shell.shopId).devices()).devices
  } catch (e) {
    error.value = failMessage(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)

/** A kassa that has not been heard from for 30 minutes is shown as offline. */
function online(d: Device): boolean {
  const t = Date.parse(d.heartbeat?.last_seen || d.last_seen)
  return Number.isFinite(t) && Date.now() - t < 30 * 60 * 1000
}
function onUnauthorized() { shell.status = 'out' }
</script>
<template>
  <div>
    <h1 class="text-2xl font-extrabold tracking-tight sm:text-3xl">Qurilmalar</h1>
    <p class="mt-1 text-sm text-mute">Kassalar va telefonlar holati. Printer, ekran va kassa raqami kassaning o‘zida sozlanadi.</p>
    <div class="mt-4">
      <StateBox :loading="loading" :error="error" :empty="!rows.length" empty-text="Hali qurilma ulanmagan." @retry="load">
        <ul class="grid gap-3 md:grid-cols-2">
          <li v-for="d in rows" :key="d.device_id" class="rounded-2xl border border-line bg-card p-4" data-test="device">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <p class="font-extrabold">{{ d.kassa_no ? `Kassa ${d.kassa_no}` : 'Qurilma' }}</p>
              <span class="rounded-full px-3 py-1 text-xs font-bold" :class="online(d) ? 'bg-brand-soft text-brand-ink' : 'bg-warn-soft text-warn'">{{ online(d) ? 'Onlayn' : 'Oflayn' }}</span>
            </div>
            <p class="num mt-1 break-all text-xs text-mute">{{ d.device_id }}</p>
            <dl class="mt-3 space-y-1 text-sm">
              <div class="flex justify-between gap-3"><dt class="text-mute">Oxirgi aloqa</dt><dd>{{ relativeTime(d.heartbeat?.last_seen || d.last_seen) }}</dd></div>
              <div class="flex justify-between gap-3"><dt class="text-mute">Versiya</dt><dd class="num">{{ d.heartbeat?.version || d.app_version || '—' }}</dd></div>
              <div v-if="d.heartbeat" class="flex justify-between gap-3"><dt class="text-mute">Yuborilmagan hodisalar</dt><dd class="num" :class="(d.heartbeat.outbox_pending ?? d.heartbeat.pending ?? 0) > 50 ? 'text-warn font-bold' : ''">{{ formatNum(d.heartbeat.outbox_pending ?? d.heartbeat.pending ?? 0) }}</dd></div>
              <div v-if="d.heartbeat?.last_backup_at" class="flex justify-between gap-3"><dt class="text-mute">Oxirgi zaxira</dt><dd class="num">{{ formatDateTime(d.heartbeat.last_backup_at) }}</dd></div>
              <div v-if="d.heartbeat?.printer_status" class="flex justify-between gap-3"><dt class="text-mute">Printer</dt><dd :class="d.heartbeat.printer_status === 'ok' ? '' : 'text-warn font-semibold'">{{ PRINTER[d.heartbeat.printer_status] ?? d.heartbeat.printer_status }}</dd></div>
            </dl>
            <p v-if="d.heartbeat?.last_error" class="mt-2 break-words rounded-xl bg-danger-soft px-3 py-2 text-xs text-danger">{{ d.heartbeat.last_error }}</p>
          </li>
        </ul>
      </StateBox>
    </div>

    <div class="mt-6 rounded-2xl border border-line bg-card p-4">
      <h2 class="font-extrabold">Ulangan sessiyalar</h2>
      <p class="mt-1 text-sm text-mute">Begona yoki yo‘qolgan qurilmani shu yerdan uzing.</p>
      <div class="mt-2"><DeviceList :shop-id="shell.shopId" @unauthorized="onUnauthorized" /></div>
      <RouterLink to="/ulash" class="btn btn-ghost btn-sm mt-3">Yangi kassani ulash</RouterLink>
    </div>
  </div>
</template>
