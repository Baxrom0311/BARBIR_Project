<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import Badge from '../components/Badge.vue'
import { api, errorText, type Plan, type Tenant } from '../lib/api'
import { ago, num, silence, STATUS_LABEL, uzs } from '../lib/format'

const route = useRoute()
const router = useRouter()

const status = ref(typeof route.query.status === 'string' ? route.query.status : '')
const plan = ref(typeof route.query.plan === 'string' ? route.query.plan : '')
const q = ref(typeof route.query.q === 'string' ? route.query.q : '')
const silentOnly = ref(route.query.silent === '1')
const tenants = ref<Tenant[]>([])
const plans = ref<Plan[]>([])
const loading = ref(false)
const error = ref('')

async function load() {
  loading.value = true
  error.value = ''
  try {
    const res = await api.tenants({ status: status.value, plan: plan.value, q: q.value.trim() })
    tenants.value = res.tenants
    plans.value = res.plans
  } catch (e) {
    error.value = errorText(e)
  } finally {
    loading.value = false
  }
}

let timer: ReturnType<typeof setTimeout> | undefined
watch([status, plan, q, silentOnly], () => {
  const query: Record<string, string> = {}
  if (status.value) query.status = status.value
  if (plan.value) query.plan = plan.value
  if (q.value.trim()) query.q = q.value.trim()
  if (silentOnly.value) query.silent = '1'
  void router.replace({ query })
  clearTimeout(timer)
  timer = setTimeout(load, 250)
})
onMounted(load)

const rows = computed(() => silentOnly.value ? tenants.value.filter((t) => t.devices > 0 && silence(t.last_seen) === 'bad') : tenants.value)

function tone(t: Tenant) {
  if (t.status === 'active') return 'ok'
  if (t.status === 'trial' || t.status === 'lead') return 'brand'
  if (t.status === 'past_due') return 'warn'
  return 'bad'
}
function seenTone(t: Tenant) {
  const s = silence(t.last_seen)
  return s === 'none' ? 'none' : s === 'ok' ? 'ok' : s === 'warn' ? 'warn' : 'bad'
}
</script>

<template>
  <div class="space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h1 class="h1">Mijozlar <span class="tnum text-mute">({{ rows.length }})</span></h1>
      <button class="btn btn-ghost btn-xs" :disabled="loading" @click="load">Yangilash</button>
    </div>

    <div class="card grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
      <div>
        <label class="label" for="f-q">Qidirish</label>
        <input id="f-q" v-model="q" class="field" type="search" placeholder="Nomi, ID yoki telefon" />
      </div>
      <div>
        <label class="label" for="f-status">Holat</label>
        <select id="f-status" v-model="status" class="field">
          <option value="">Hammasi</option>
          <option v-for="(label, code) in STATUS_LABEL" :key="code" :value="code">{{ label }}</option>
        </select>
      </div>
      <div>
        <label class="label" for="f-plan">Tarif</label>
        <select id="f-plan" v-model="plan" class="field">
          <option value="">Hammasi</option>
          <option v-for="p in plans" :key="p.code" :value="p.code">{{ p.name }}</option>
        </select>
      </div>
      <label class="flex min-h-[44px] items-center gap-2 self-end text-sm font-semibold">
        <input v-model="silentOnly" type="checkbox" class="h-5 w-5 accent-[#F97316]" />
        Faqat 24 soatdan ko'p jim
      </label>
    </div>

    <p v-if="error" class="alert-box" role="alert">{{ error }}</p>

    <div class="card overflow-x-auto p-0">
      <table class="tbl min-w-[860px]">
        <thead>
          <tr>
            <th>Mijoz</th><th>Holat</th><th>Tarif</th><th>Egasi</th><th class="text-right">Qurilma</th>
            <th>Oxirgi faollik</th><th class="text-right">Ogohl.</th><th class="text-right">Savdo (7 kun)</th>
          </tr>
        </thead>
        <tbody>
          <tr v-if="loading && !rows.length"><td colspan="8" class="py-6 text-center text-mute"><span class="spinner" /> Yuklanmoqda…</td></tr>
          <tr v-else-if="!rows.length"><td colspan="8" class="py-6 text-center text-mute">Mijoz topilmadi.</td></tr>
          <tr v-for="t in rows" :key="t.shop_id" class="hover:bg-canvas">
            <td>
              <RouterLink :to="`/mijozlar/${encodeURIComponent(t.shop_id)}`" class="font-bold text-brand-ink underline">
                {{ t.name || 'Nomsiz' }}
              </RouterLink>
              <div class="font-mono text-xs text-mute">{{ t.shop_id }}</div>
              <Badge v-if="!t.registered" tone="warn" class="mt-1">Ro'yxatda yo'q</Badge>
            </td>
            <td><Badge :tone="tone(t)">{{ STATUS_LABEL[t.status] ?? t.status }}</Badge></td>
            <td>{{ plans.find((p) => p.code === t.plan_code)?.name || t.plan_code || '—' }}</td>
            <td class="tnum whitespace-nowrap">{{ t.owner_phone || '—' }}</td>
            <td class="tnum text-right">{{ t.devices }}</td>
            <td><Badge :tone="seenTone(t)">{{ ago(t.last_seen) }}</Badge></td>
            <td class="tnum text-right">
              <span :class="t.open_critical ? 'font-extrabold text-danger' : ''">{{ t.open_alerts }}</span>
            </td>
            <td class="tnum whitespace-nowrap text-right">
              {{ num(t.sales_7d) }} chek<div class="text-xs text-mute">{{ uzs(t.revenue_7d_uzs) }}</div>
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </div>
</template>
