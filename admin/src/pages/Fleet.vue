<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import Badge from '../components/Badge.vue'
import { api, errorText, type Fleet, type FleetDevice, type FleetShop } from '../lib/api'
import { ago, ageSeconds, silence } from '../lib/format'

const fleet = ref<Fleet | null>(null)
const loading = ref(false)
const error = ref('')
const filter = ref<'all' | 'silent' | 'failed' | 'check'>('all')
const version = ref('')
const q = ref('')

async function load() {
  loading.value = true
  error.value = ''
  try {
    fleet.value = await api.fleet()
  } catch (e) {
    error.value = errorText(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)

const rows = computed(() => {
  const out: { shop: FleetShop; d: FleetDevice }[] = []
  for (const s of fleet.value?.shops ?? []) {
    for (const d of s.devices) out.push({ shop: s, d })
  }
  const needle = q.value.trim().toLowerCase()
  return out.filter(({ shop, d }) => {
    if (version.value && d.version !== version.value) return false
    if (needle && !`${shop.name} ${shop.shop_id} ${d.device_id}`.toLowerCase().includes(needle)) return false
    if (filter.value === 'silent') { const a = ageSeconds(d.last_seen); return !d.revoked && (a === null || a > 86400) }
    if (filter.value === 'failed') return d.failed > 0
    if (filter.value === 'check') return d.quick_check_ok === false
    return true
  }).sort((a, b) => (a.d.last_seen ?? '').localeCompare(b.d.last_seen ?? ''))
})

const versions = computed(() => {
  const m: Record<string, number> = {}
  for (const s of fleet.value?.shops ?? []) for (const d of s.devices) if (d.version) m[d.version] = (m[d.version] ?? 0) + 1
  return Object.entries(m).sort((a, b) => b[1] - a[1])
})

function tone(iso: string | null) {
  const s = silence(iso)
  return s === 'none' ? 'none' : s === 'ok' ? 'ok' : s === 'warn' ? 'warn' : 'bad'
}
</script>

<template>
  <div class="space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h1 class="h1">Qurilmalar <span class="tnum text-mute">({{ rows.length }})</span></h1>
      <button class="btn btn-ghost btn-xs" :disabled="loading" @click="load">Yangilash</button>
    </div>
    <div class="card grid gap-3 sm:grid-cols-3">
      <div>
        <label class="label" for="fl-q">Qidirish</label>
        <input id="fl-q" v-model="q" class="field" type="search" placeholder="Do'kon yoki qurilma" />
      </div>
      <div>
        <label class="label" for="fl-f">Filtr</label>
        <select id="fl-f" v-model="filter" class="field">
          <option value="all">Hammasi</option>
          <option value="silent">24 soatdan ko'p jim</option>
          <option value="failed">Sinxron xatosi bor</option>
          <option value="check">Baza tekshiruvi xato</option>
        </select>
      </div>
      <div>
        <label class="label" for="fl-v">Versiya</label>
        <select id="fl-v" v-model="version" class="field">
          <option value="">Hammasi</option>
          <option v-for="[v, n] in versions" :key="v" :value="v">{{ v }} ({{ n }})</option>
        </select>
      </div>
    </div>
    <p v-if="error" class="alert-box" role="alert">{{ error }}</p>
    <div class="card overflow-x-auto p-0">
      <table class="tbl min-w-[860px]">
        <thead><tr><th>Do'kon</th><th>Qurilma</th><th>Versiya</th><th>Oxirgi aloqa</th><th class="text-right">Navbat / xato</th><th>Zaxira</th><th>Baza</th></tr></thead>
        <tbody>
          <tr v-if="!rows.length"><td colspan="7" class="py-6 text-center text-mute">{{ loading ? 'Yuklanmoqda…' : "Qurilma yo'q." }}</td></tr>
          <tr v-for="{ shop, d } in rows" :key="shop.shop_id + d.device_id">
            <td>
              <RouterLink :to="`/mijozlar/${encodeURIComponent(shop.shop_id)}`" class="font-semibold text-brand-ink underline">{{ shop.name || shop.shop_id }}</RouterLink>
              <div v-if="shop.license" class="text-xs text-mute">{{ shop.license.state }}<template v-if="shop.license.days_left !== null">, {{ shop.license.days_left }} kun</template></div>
            </td>
            <td>
              {{ d.kind === 'kassa' ? `Kassa ${d.kassa_no || '?'}` : 'Telefon / boshqa' }}
              <Badge v-if="d.revoked" tone="none">uzilgan</Badge>
              <div class="font-mono text-xs text-mute">{{ d.device_id }}</div>
            </td>
            <td class="text-xs">{{ d.version || '—' }}</td>
            <td><Badge :tone="tone(d.last_seen)">{{ ago(d.last_seen) }}</Badge></td>
            <td class="tnum text-right">{{ d.pending }} / <span :class="d.failed ? 'font-bold text-danger' : ''">{{ d.failed }}</span></td>
            <td class="text-xs">{{ d.last_backup_at ? ago(d.last_backup_at) : '—' }}</td>
            <td><Badge v-if="d.quick_check_ok !== null" :tone="d.quick_check_ok ? 'ok' : 'bad'">{{ d.quick_check_ok ? 'OK' : 'Xato' }}</Badge><span v-else class="text-mute">—</span></td>
          </tr>
        </tbody>
      </table>
    </div>
  </div>
</template>
