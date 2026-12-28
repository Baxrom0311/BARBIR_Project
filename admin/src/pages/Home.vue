<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import Kpi from '../components/Kpi.vue'
import Badge from '../components/Badge.vue'
import { api, errorText, type Alert, type Fleet, type Tenant } from '../lib/api'
import { ago, ageSeconds, RULE_LABEL, STATUS_LABEL } from '../lib/format'

const tenants = ref<Tenant[]>([])
const fleet = ref<Fleet | null>(null)
const alerts = ref<Alert[]>([])
const loading = ref(true)
const error = ref('')

async function load() {
  loading.value = true
  error.value = ''
  const [t, f, a] = await Promise.allSettled([api.tenants(), api.fleet(), api.alerts('open')])
  if (t.status === 'fulfilled') tenants.value = t.value.tenants
  if (f.status === 'fulfilled') fleet.value = f.value
  if (a.status === 'fulfilled') alerts.value = a.value.alerts
  const failed = [t, f, a].find((r) => r.status === 'rejected') as PromiseRejectedResult | undefined
  if (failed) error.value = errorText(failed.reason)
  loading.value = false
}
onMounted(load)

const byStatus = computed(() => {
  const m: Record<string, number> = {}
  for (const t of tenants.value) m[t.status] = (m[t.status] ?? 0) + 1
  return m
})

// Silent kassas: a kassa (not revoked) whose last activity is older than 24 hours.
const silentDevices = computed(() => {
  const out: { shop: string; name: string; device: string; kassa: number; last: string | null }[] = []
  for (const s of fleet.value?.shops ?? []) {
    for (const d of s.devices) {
      if (d.kind !== 'kassa' || d.revoked) continue
      const age = ageSeconds(d.last_seen)
      if (age === null || age > 86400) out.push({ shop: s.shop_id, name: s.name, device: d.device_id, kassa: d.kassa_no, last: d.last_seen })
    }
  }
  return out.sort((a, b) => (a.last ?? '').localeCompare(b.last ?? ''))
})

const critical = computed(() => alerts.value.filter((a) => a.severity === 'critical'))
const newShops = computed(() => tenants.value.filter((t) => {
  const age = ageSeconds(t.created_at)
  return age !== null && age <= 7 * 86400
}))
const unregistered = computed(() => tenants.value.filter((t) => !t.registered).length)
</script>

<template>
  <div class="space-y-6">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h1 class="h1">Bosh sahifa</h1>
      <button class="btn btn-ghost btn-xs" :disabled="loading" @click="load">Yangilash</button>
    </div>
    <p v-if="error" class="alert-box" role="alert">{{ error }}</p>

    <div class="grid grid-cols-2 gap-3 lg:grid-cols-4">
      <Kpi label="Mijozlar" :value="tenants.length" :hint="`Faol: ${byStatus.active ?? 0}, sinov: ${byStatus.trial ?? 0}`" to="/mijozlar" />
      <Kpi label="Jim kassalar (24 soat+)" :value="silentDevices.length" :tone="silentDevices.length ? 'bad' : 'ok'" to="/qurilmalar" />
      <Kpi label="Jiddiy ogohlantirishlar" :value="critical.length" :tone="critical.length ? 'bad' : 'ok'" to="/ogohlantirishlar" />
      <Kpi label="Yangi mijozlar (7 kun)" :value="newShops.length" :hint="unregistered ? `${unregistered} tasi ro'yxatga olinmagan` : undefined" />
    </div>

    <section class="card">
      <h2 class="h2 mb-3">Holat bo'yicha mijozlar</h2>
      <div class="flex flex-wrap gap-2">
        <RouterLink v-for="(label, code) in STATUS_LABEL" :key="code" :to="{ path: '/mijozlar', query: { status: code } }" class="btn btn-ghost btn-xs">
          {{ label }} <span class="tnum font-extrabold">{{ byStatus[code] ?? 0 }}</span>
        </RouterLink>
      </div>
    </section>

    <div class="grid gap-4 xl:grid-cols-2">
      <section class="card">
        <h2 class="h2 mb-3">Jiddiy ogohlantirishlar</h2>
        <p v-if="!critical.length" class="text-sm text-mute">Hozir jiddiy ogohlantirish yo'q.</p>
        <ul v-else class="divide-y divide-line">
          <li v-for="a in critical.slice(0, 10)" :key="a.id" class="flex items-start justify-between gap-3 py-2 text-sm">
            <div class="min-w-0">
              <div class="font-semibold">{{ RULE_LABEL[a.rule] ?? a.rule }}</div>
              <RouterLink v-if="a.shop_id" :to="`/mijozlar/${encodeURIComponent(a.shop_id)}`" class="text-brand-ink underline">
                {{ a.shop_name || a.shop_id }}
              </RouterLink>
              <span v-else class="text-mute">Server</span>
            </div>
            <Badge tone="bad">{{ ago(a.first_seen) }}</Badge>
          </li>
        </ul>
      </section>
      <section class="card">
        <h2 class="h2 mb-3">Jim kassalar</h2>
        <p v-if="!silentDevices.length" class="text-sm text-mute">Hamma kassalar oxirgi 24 soatda aloqada bo'lgan.</p>
        <ul v-else class="divide-y divide-line">
          <li v-for="d in silentDevices.slice(0, 10)" :key="d.shop + d.device" class="flex items-start justify-between gap-3 py-2 text-sm">
            <div class="min-w-0">
              <RouterLink :to="`/mijozlar/${encodeURIComponent(d.shop)}`" class="font-semibold text-brand-ink underline">{{ d.name || d.shop }}</RouterLink>
              <div class="truncate text-xs text-mute">Kassa {{ d.kassa || '?' }} · {{ d.device }}</div>
            </div>
            <Badge tone="bad">{{ ago(d.last) }}</Badge>
          </li>
        </ul>
      </section>
    </div>
  </div>
</template>
