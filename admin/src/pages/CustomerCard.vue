<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue'
import Badge from '../components/Badge.vue'
import BillingSection from '../components/BillingSection.vue'
import { api, errorText, type DeviceCommand, type RegistryLicense, type TenantCard } from '../lib/api'
import { can } from '../lib/session'
import {
  ago, BUSINESS_LABEL, bytes, dt, maskKey, MODULE_LABEL, RULE_LABEL, SEVERITY_LABEL, silence, STATUS_LABEL, uzs, num,
} from '../lib/format'

const props = defineProps<{ shop: string }>()

const card = ref<TenantCard | null>(null)
const loading = ref(true)
const error = ref('')
const notice = ref('')
const saving = ref(false)
const form = reactive({ status: '', plan_code: '', notes: '' })
const diag = reactive<Record<string, { busy: boolean; commands: DeviceCommand[] | null; open: boolean }>>({})

const canSupport = computed(() => can('support'))
const canOwner = computed(() => can('owner'))

async function load() {
  loading.value = true
  error.value = ''
  try {
    const c = await api.tenant(props.shop)
    card.value = c
    form.status = c.tenant.status
    form.plan_code = c.tenant.plan_code
    form.notes = c.tenant.notes
  } catch (e) {
    error.value = errorText(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)
watch(() => props.shop, load)

function flash(msg: string) {
  notice.value = msg
  setTimeout(() => { if (notice.value === msg) notice.value = '' }, 4000)
}

async function saveTenant() {
  if (!card.value) return
  saving.value = true
  error.value = ''
  try {
    const t = card.value.tenant
    const body: { status?: string; plan_code?: string; notes?: string } = {}
    if (form.status !== t.status) body.status = form.status
    if (form.plan_code !== t.plan_code) body.plan_code = form.plan_code
    if (form.notes !== t.notes) body.notes = form.notes
    if (!Object.keys(body).length) { flash("O'zgarish yo'q."); return }
    await api.patchTenant(props.shop, body)
    flash('Saqlandi.')
    await load()
  } catch (e) {
    error.value = errorText(e)
  } finally {
    saving.value = false
  }
}

// ---- modules ----
const modules = computed(() => card.value?.modules)
const businessTypes = computed(() => Object.keys(modules.value?.defaults ?? {}))
function moduleOn(code: string) { return !!modules.value?.effective.includes(code) }
async function toggleModule(code: string, businessType?: string) {
  const m = modules.value
  if (!m) return
  const next: Record<string, boolean> = {}
  for (const def of m.registry) if (def.kind !== 'soon') next[def.code] = m.effective.includes(def.code)
  if (code) next[code] = !next[code]
  try {
    const view = await api.putModules(props.shop, { business_type: businessType ?? m.business_type, modules: next })
    if (card.value) card.value.modules = view
    flash('Modullar saqlandi.')
  } catch (e) {
    error.value = errorText(e)
  }
}

// ---- diagnostics ----
function diagState(id: string) {
  if (!diag[id]) diag[id] = { busy: false, commands: null, open: false }
  return diag[id]
}
async function requestDiag(id: string) {
  const s = diagState(id)
  s.busy = true
  try {
    const res = await api.requestDiagnostics(props.shop, id)
    flash(res.created ? "Diagnostika so'raldi: kassa keyingi aloqada (5 daqiqagacha) yuboradi." : "So'rov allaqachon navbatda.")
    await showDiag(id, true)
  } catch (e) {
    error.value = errorText(e)
  } finally {
    s.busy = false
  }
}
async function showDiag(id: string, keepOpen = false) {
  const s = diagState(id)
  if (s.open && !keepOpen) { s.open = false; return }
  try {
    s.commands = (await api.diagnostics(props.shop, id)).commands
    s.open = true
  } catch (e) {
    error.value = errorText(e)
  }
}

// ---- licenses ----
async function extend(l: RegistryLicense) {
  const raw = window.prompt(`${maskKey(l.key, l.key_last4)}: necha kun qo'shilsin?`, '30')
  const days = raw ? parseInt(raw, 10) : NaN
  if (!Number.isFinite(days) || days < 1 || days > 3660) return
  try { await api.extendLicense(l.key, days); flash(`${days} kun qo'shildi.`); await load() } catch (e) { error.value = errorText(e) }
}
async function release(l: RegistryLicense) {
  if (!window.confirm("Litsenziyaning barcha qurilma o'rinlari bo'shatilsinmi? (kompyuter almashtirilganda)")) return
  try { await api.releaseLicense(l.key); flash("Qurilma o'rinlari bo'shatildi."); await load() } catch (e) { error.value = errorText(e) }
}
async function revoke(l: RegistryLicense) {
  if (!window.confirm("Litsenziya BEKOR qilinsinmi? Kassa ishlashdan to'xtaydi. Bu amalni qaytarib bo'lmaydi.")) return
  try { await api.revokeLicense(l.key); flash('Litsenziya bekor qilindi.'); await load() } catch (e) { error.value = errorText(e) }
}

// ---- alerts ----
async function ack(id: number) {
  try { await api.ackAlert(id); await load() } catch (e) { error.value = errorText(e) }
}

function hbTone(iso: string | null | undefined) {
  const s = silence(iso)
  return s === 'none' ? 'none' : s === 'ok' ? 'ok' : s === 'warn' ? 'warn' : 'bad'
}
function sevTone(s: string) { return s === 'critical' ? 'bad' : s === 'warn' ? 'warn' : 'info' }
function pretty(v: unknown) {
  try { return JSON.stringify(v, null, 2) } catch { return String(v) }
}
</script>

<template>
  <div class="space-y-5">
    <RouterLink to="/mijozlar" class="text-sm font-semibold text-brand-ink underline">← Mijozlar</RouterLink>
    <p v-if="loading && !card" class="text-mute"><span class="spinner" /> Yuklanmoqda…</p>
    <p v-if="error" class="alert-box" role="alert">{{ error }}</p>
    <p v-if="notice" class="ok-box" role="status">{{ notice }}</p>

    <template v-if="card">
      <header class="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h1 class="h1">{{ card.tenant.name || 'Nomsiz mijoz' }}</h1>
          <div class="font-mono text-xs text-mute">{{ card.tenant.shop_id }}</div>
          <div class="mt-2 flex flex-wrap gap-2">
            <Badge tone="brand">{{ STATUS_LABEL[card.tenant.status] ?? card.tenant.status }}</Badge>
            <Badge v-if="card.tenant.business_type">{{ BUSINESS_LABEL[card.tenant.business_type] ?? card.tenant.business_type }}</Badge>
            <Badge v-if="!card.tenant.registered" tone="warn">Ro'yxatda yo'q (saqlanganda yaratiladi)</Badge>
            <Badge v-if="card.license_info" :tone="card.license_info.state === 'active' ? 'ok' : card.license_info.state === 'trial' ? 'brand' : 'bad'">
              Litsenziya: {{ card.license_info.state }}<template v-if="card.license_info.days_left !== null">, {{ card.license_info.days_left }} kun</template>
            </Badge>
          </div>
        </div>
        <button class="btn btn-ghost btn-xs" :disabled="loading" @click="load">Yangilash</button>
      </header>

      <div class="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
        <div class="card"><div class="text-xs font-bold text-mute">EGASI</div><div class="tnum mt-1 font-bold">{{ card.tenant.owner_phone || '—' }}</div></div>
        <div class="card"><div class="text-xs font-bold text-mute">OXIRGI FAOLLIK</div><div class="mt-1 font-bold">{{ ago(card.tenant.last_seen) }}</div></div>
        <div class="card"><div class="text-xs font-bold text-mute">SAVDO (7 KUN)</div><div class="tnum mt-1 font-bold">{{ num(card.tenant.sales_7d) }} chek · {{ uzs(card.tenant.revenue_7d_uzs) }}</div></div>
        <div class="card"><div class="text-xs font-bold text-mute">QO'SHILGAN</div><div class="mt-1 font-bold">{{ dt(card.tenant.created_at) }}</div></div>
      </div>

      <section class="card">
        <h2 class="h2 mb-3">Holat, tarif va izoh</h2>
        <form class="grid gap-3 md:grid-cols-3" @submit.prevent="saveTenant">
          <div>
            <label class="label" for="c-status">Holat</label>
            <select id="c-status" v-model="form.status" class="field" :disabled="!canSupport">
              <option v-for="s in card.statuses" :key="s" :value="s">{{ STATUS_LABEL[s] ?? s }}</option>
            </select>
          </div>
          <div>
            <label class="label" for="c-plan">Tarif</label>
            <select id="c-plan" v-model="form.plan_code" class="field" :disabled="!canSupport">
              <option value="">Tanlanmagan</option>
              <option v-for="p in card.plans" :key="p.code" :value="p.code">{{ p.name }} ({{ uzs(p.price_uzs) }} / {{ p.period_days }} kun)</option>
            </select>
          </div>
          <div class="md:col-span-3">
            <label class="label" for="c-notes">Izoh (faqat jamoa ko'radi)</label>
            <textarea id="c-notes" v-model="form.notes" class="field min-h-[96px] py-2" maxlength="4000" :disabled="!canSupport" />
          </div>
          <div class="md:col-span-3 flex flex-wrap items-center gap-3">
            <button v-if="canSupport" class="btn btn-primary" :disabled="saving"><span v-if="saving" class="spinner" />Saqlash</button>
            <span class="text-xs text-mute">Holat va tarif faqat yozuv: litsenziyani o'zgartirmaydi (pastdagi litsenziya amallaridan foydalaning).</span>
          </div>
        </form>
      </section>

      <BillingSection :shop="card.tenant.shop_id" :shop-name="card.tenant.name" :plans="card.plans" />

      <section class="card overflow-x-auto">
        <h2 class="h2 mb-3">Qurilmalar ({{ card.devices.length }})</h2>
        <p v-if="!card.devices.length" class="text-sm text-mute">Qurilma ulanmagan.</p>
        <table v-else class="tbl min-w-[900px]">
          <thead>
            <tr><th>Kassa</th><th>Versiya</th><th>Oxirgi aloqa</th><th>Navbat</th><th>Printer</th><th>Disk / baza</th><th>Litsenziya</th><th /></tr>
          </thead>
          <tbody>
            <template v-for="d in card.devices" :key="d.device_id">
              <tr>
                <td>
                  <div class="font-bold">{{ d.kassa_no ? `Kassa ${d.kassa_no}` : 'Qurilma' }}</div>
                  <div class="font-mono text-xs text-mute">{{ d.device_id }}</div>
                </td>
                <td class="text-xs">{{ d.heartbeat?.version || d.app_version || '—' }}<div class="text-mute">{{ d.heartbeat?.os_version }}</div></td>
                <td><Badge :tone="hbTone(d.heartbeat?.last_seen || d.last_seen)">{{ ago(d.heartbeat?.last_seen || d.last_seen) }}</Badge></td>
                <td class="tnum text-xs">
                  <template v-if="d.heartbeat">
                    {{ d.heartbeat.pending }} kutmoqda
                    <div :class="d.heartbeat.failed ? 'font-bold text-danger' : 'text-mute'">{{ d.heartbeat.failed }} xato</div>
                  </template>
                  <span v-else class="text-mute">—</span>
                </td>
                <td class="text-xs">
                  <Badge v-if="d.heartbeat?.printer_status" :tone="d.heartbeat.printer_status === 'ok' ? 'ok' : 'bad'">{{ d.heartbeat.printer_status }}</Badge>
                  <span v-else class="text-mute">—</span>
                </td>
                <td class="tnum text-xs">{{ bytes(d.heartbeat?.free_disk_bytes) }} bo'sh<div class="text-mute">baza {{ bytes(d.heartbeat?.db_size_bytes) }}</div></td>
                <td class="text-xs">
                  {{ d.heartbeat?.license_state || '—' }}
                  <div v-if="d.heartbeat?.license_days_left !== undefined" class="text-mute">{{ d.heartbeat?.license_days_left }} kun</div>
                </td>
                <td class="whitespace-nowrap text-right">
                  <button v-if="canSupport" class="btn btn-ghost btn-xs" :disabled="diag[d.device_id]?.busy" @click="requestDiag(d.device_id)">Diagnostika so'rash</button>
                  <button class="btn btn-ghost btn-xs ml-1" @click="showDiag(d.device_id)">Ko'rish</button>
                </td>
              </tr>
              <tr v-if="d.heartbeat?.last_error || d.heartbeat?.integrity_check && d.heartbeat.integrity_check !== 'ok'">
                <td colspan="8" class="text-xs text-danger">
                  <span v-if="d.heartbeat?.last_error">Oxirgi xato: {{ d.heartbeat.last_error }}</span>
                  <span v-if="d.heartbeat?.integrity_check && d.heartbeat.integrity_check !== 'ok'"> · Baza tekshiruvi: {{ d.heartbeat.integrity_check }}</span>
                </td>
              </tr>
              <tr v-if="diag[d.device_id]?.open">
                <td colspan="8">
                  <p v-if="!diag[d.device_id].commands?.length" class="text-xs text-mute">Diagnostika hali so'ralmagan.</p>
                  <div v-for="c in diag[d.device_id].commands ?? []" :key="c.id" class="mb-2 rounded-xl bg-canvas p-3 text-xs">
                    <div class="font-semibold">
                      {{ dt(c.created_at) }} ·
                      <span v-if="c.done_at" class="text-ok">tayyor {{ dt(c.done_at) }}</span>
                      <span v-else-if="c.delivered_at">kassaga yetkazildi, javob kutilmoqda</span>
                      <span v-else>navbatda</span>
                    </div>
                    <pre v-if="c.result" class="mt-2 max-h-80 overflow-auto whitespace-pre-wrap break-all font-mono">{{ pretty(c.result) }}</pre>
                  </div>
                </td>
              </tr>
            </template>
          </tbody>
        </table>
      </section>

      <section class="card overflow-x-auto">
        <h2 class="h2 mb-3">Litsenziyalar</h2>
        <p v-if="!card.registry_licenses.length && !card.registry_trials.length && !card.licenses.length" class="text-sm text-mute">Litsenziya yoki sinov topilmadi.</p>
        <table v-if="card.registry_licenses.length" class="tbl mb-4 min-w-[720px]">
          <thead><tr><th>Kalit</th><th>Mijoz</th><th>Holat</th><th>Tugaydi</th><th class="text-right">Qurilma</th><th /></tr></thead>
          <tbody>
            <tr v-for="l in card.registry_licenses" :key="l.key_last4 + (l.created_at ?? '')">
              <td class="font-mono text-xs">{{ maskKey(l.key, l.key_last4) }}</td>
              <td>{{ l.customer || '—' }}</td>
              <td><Badge :tone="l.status === 'active' ? 'ok' : 'bad'">{{ l.status === 'active' ? 'Faol' : 'Bekor qilingan' }}</Badge></td>
              <td>{{ l.valid_until ? dt(l.valid_until) : 'Aktivlashtirilmagan' }}</td>
              <td class="tnum text-right">{{ l.activations }} / {{ l.max_devices }}</td>
              <td class="whitespace-nowrap text-right">
                <template v-if="l.key && l.status === 'active'">
                  <button v-if="canSupport" class="btn btn-ghost btn-xs" @click="extend(l)">Uzaytirish</button>
                  <button v-if="canSupport" class="btn btn-ghost btn-xs ml-1" @click="release(l)">O'rinlarni bo'shatish</button>
                  <button v-if="canOwner" class="btn btn-danger btn-xs ml-1" @click="revoke(l)">Bekor qilish</button>
                </template>
              </td>
            </tr>
          </tbody>
        </table>
        <table v-if="card.registry_trials.length" class="tbl mb-4 min-w-[560px]">
          <thead><tr><th>Sinov</th><th>Boshlangan</th><th>Tugaydi</th><th class="text-right">Qurilma</th><th>Holat</th></tr></thead>
          <tbody>
            <tr v-for="t in card.registry_trials" :key="t.id">
              <td class="font-mono text-xs">{{ t.id }}</td>
              <td>{{ dt(t.started_at) }}</td>
              <td>{{ dt(t.ends_at) }}</td>
              <td class="tnum text-right">{{ t.devices }}</td>
              <td><Badge :tone="t.blocked ? 'bad' : 'brand'">{{ t.blocked ? 'Bloklangan' : 'Sinov' }}</Badge></td>
            </tr>
          </tbody>
        </table>
        <details v-if="card.licenses.length" class="text-sm">
          <summary class="cursor-pointer font-semibold text-mute">PostgreSQL nusxasi ({{ card.licenses.length }})</summary>
          <table class="tbl mt-2 min-w-[640px]">
            <thead><tr><th>ID</th><th>Turi</th><th>Holat</th><th>Tugaydi</th><th class="text-right">Qurilma</th></tr></thead>
            <tbody>
              <tr v-for="l in card.licenses" :key="l.id">
                <td class="font-mono text-xs">{{ l.kind === 'license' ? `••••-${l.key_last4}` : l.id }}</td>
                <td>{{ l.kind === 'license' ? 'Litsenziya' : 'Sinov' }}</td>
                <td>{{ l.status }}</td>
                <td>{{ dt(l.expires_at) }}</td>
                <td class="tnum text-right">{{ l.devices }} / {{ l.device_limit }}</td>
              </tr>
            </tbody>
          </table>
        </details>
      </section>

      <section v-if="modules" class="card">
        <h2 class="h2 mb-3">Biznes turi va modullar</h2>
        <div class="mb-3 max-w-xs">
          <label class="label" for="c-btype">Biznes turi</label>
          <select id="c-btype" class="field" :value="modules.business_type" :disabled="!canSupport" @change="toggleModule('', ($event.target as HTMLSelectElement).value)">
            <option v-for="b in businessTypes" :key="b" :value="b">{{ BUSINESS_LABEL[b] ?? b }}</option>
          </select>
        </div>
        <div class="grid gap-2 sm:grid-cols-2 lg:grid-cols-3">
          <label
            v-for="m in modules.registry"
            :key="m.code"
            class="flex min-h-[44px] items-center gap-3 rounded-xl border border-line px-3 text-sm"
            :class="m.kind === 'soon' ? 'opacity-50' : ''"
          >
            <input
              type="checkbox"
              class="h-5 w-5 accent-[#F97316]"
              :checked="moduleOn(m.code)"
              :disabled="!canSupport || m.kind === 'soon'"
              @change="toggleModule(m.code)"
            />
            <span>{{ MODULE_LABEL[m.code] ?? m.code }}<span v-if="m.kind === 'soon'" class="text-xs text-mute"> · tez orada</span></span>
          </label>
        </div>
        <p v-if="!modules.configured" class="mt-2 text-xs text-mute">Profil hali saqlanmagan: hamma tayyor modul yoqiq.</p>
      </section>

      <section class="card">
        <h2 class="h2 mb-3">Ogohlantirishlar</h2>
        <p v-if="!card.alerts?.length" class="text-sm text-mute">Ogohlantirish yo'q.</p>
        <ul v-else class="divide-y divide-line">
          <li v-for="a in card.alerts" :key="a.id" class="flex flex-wrap items-start justify-between gap-2 py-2 text-sm">
            <div class="min-w-0">
              <div class="font-semibold">{{ RULE_LABEL[a.rule] ?? a.rule }} <span v-if="a.device_id" class="font-mono text-xs text-mute">· {{ a.device_id }}</span></div>
              <div class="text-xs text-mute">
                {{ dt(a.first_seen) }} — {{ a.resolved_at ? `yopildi ${dt(a.resolved_at)}` : 'ochiq' }}
                <template v-if="a.acked_at"> · ko'rildi: {{ a.acked_by }}</template>
              </div>
            </div>
            <div class="flex items-center gap-2">
              <Badge :tone="a.resolved_at ? 'none' : sevTone(a.severity)">{{ SEVERITY_LABEL[a.severity] ?? a.severity }}</Badge>
              <button v-if="canSupport && !a.resolved_at && !a.acked_at" class="btn btn-ghost btn-xs" @click="ack(a.id)">Ko'rdim</button>
            </div>
          </li>
        </ul>
      </section>

      <section v-if="card.sync_rejections.length" class="card overflow-x-auto">
        <h2 class="h2 mb-3">Rad etilgan sinxron hodisalar</h2>
        <table class="tbl min-w-[480px]">
          <thead><tr><th>Vaqt</th><th>Qurilma</th><th class="text-right">Rad etildi</th></tr></thead>
          <tbody>
            <tr v-for="(r, i) in card.sync_rejections" :key="i">
              <td>{{ dt(r.created_at) }}</td><td class="font-mono text-xs">{{ r.device_id || '—' }}</td><td class="tnum text-right">{{ r.rejected }}</td>
            </tr>
          </tbody>
        </table>
      </section>

      <section class="card overflow-x-auto">
        <h2 class="h2 mb-3">Audit (shu mijoz)</h2>
        <p v-if="!card.audit.length" class="text-sm text-mute">Hali hech qanday admin amali yo'q.</p>
        <table v-else class="tbl min-w-[640px]">
          <thead><tr><th>Vaqt</th><th>Kim</th><th>Amal</th><th>Tafsilot</th></tr></thead>
          <tbody>
            <tr v-for="e in card.audit" :key="e.id">
              <td class="whitespace-nowrap">{{ dt(e.at) }}</td>
              <td class="text-xs">{{ e.actor }}</td>
              <td class="font-mono text-xs">{{ e.action }}</td>
              <td><code class="break-all text-xs text-mute">{{ JSON.stringify(e.details) }}</code></td>
            </tr>
          </tbody>
        </table>
      </section>
    </template>
  </div>
</template>
