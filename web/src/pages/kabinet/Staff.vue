<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import { bo, failMessage, SAVED_NOTE, shell, type Staff } from '../../lib/backoffice'
import { ROLE_LABEL, formatDateTime } from '../../lib/format'
import StateBox from '../../components/bo/StateBox.vue'
import Notice from '../../components/bo/Notice.vue'

// Cashiers and storekeepers. The PIN is hashed on the server in the kassa format and never shown again; the owner's
// own PIN is changed on each kassa only.
const rows = ref<Staff[]>([])
const loading = ref(true)
const error = ref('')
const editing = ref<Staff | null>(null)
const formOpen = ref(false)
const f = reactive({ full_name: '', role: 'kassir', pin: '', phone: '', max_discount_pct: '5', active: true })
const busy = ref(false)
const ok = ref('')
const err = ref('')

async function load() {
  loading.value = true
  error.value = ''
  try {
    rows.value = (await bo(shell.shopId).staff()).staff
  } catch (e) {
    error.value = failMessage(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)

function openNew() {
  editing.value = null
  Object.assign(f, { full_name: '', role: 'kassir', pin: '', phone: '', max_discount_pct: '5', active: true })
  ok.value = ''
  err.value = ''
  formOpen.value = true
}
function openEdit(s: Staff) {
  editing.value = s
  Object.assign(f, { full_name: s.full_name, role: s.role, pin: '', phone: s.phone, max_discount_pct: String(s.max_discount_pct), active: s.active })
  ok.value = ''
  err.value = ''
  formOpen.value = true
}
function randomPin() {
  const a = new Uint32Array(1)
  crypto.getRandomValues(a)
  f.pin = String(a[0] % 10000).padStart(4, '0')
}

async function save() {
  ok.value = ''
  err.value = ''
  if (f.full_name.trim().length < 2) { err.value = 'Ismni kiriting.'; return }
  if (f.pin && !/^\d{4}$/.test(f.pin)) { err.value = 'PIN-kod aynan 4 ta raqam bo‘lishi kerak.'; return }
  if (!editing.value && !f.pin) { err.value = 'Yangi xodimga PIN-kod bering.'; return }
  const disc = parseInt(f.max_discount_pct, 10)
  if (!Number.isFinite(disc) || disc < 0 || disc > 100) { err.value = 'Chegirma 0 dan 100 foizgacha.'; return }
  busy.value = true
  try {
    const body = { full_name: f.full_name.trim(), role: f.role, phone: f.phone.trim(), max_discount_pct: disc, ...(f.pin ? { pin: f.pin } : {}) }
    const api = bo(shell.shopId)
    if (editing.value) await api.updateStaff(editing.value.id, { ...body, active: f.active })
    else await api.createStaff(body)
    ok.value = f.pin ? `${SAVED_NOTE} PIN: ${f.pin} — xodimga ayting, u boshqa ko‘rsatilmaydi.` : SAVED_NOTE
    f.pin = ''
    await load()
    editing.value = rows.value.find((r) => r.full_name === body.full_name) ?? editing.value
  } catch (e) {
    err.value = failMessage(e)
  } finally {
    busy.value = false
  }
}
</script>
<template>
  <div>
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h1 class="text-2xl font-extrabold tracking-tight sm:text-3xl">Xodimlar</h1>
      <button type="button" class="btn btn-primary btn-sm" data-test="new-staff" @click="openNew">+ Yangi xodim</button>
    </div>
    <p class="mt-1 text-sm text-mute">Kassir va omborchi kassaga o‘z PIN-kodi bilan kiradi. Egasining PIN-kodi har kassada o‘zgartiriladi.</p>

    <form v-if="formOpen" class="mt-4 grid gap-3 rounded-2xl border border-line bg-card p-4 sm:grid-cols-2" novalidate data-test="staff-form" @submit.prevent="save">
      <h2 class="font-extrabold sm:col-span-2">{{ editing ? 'Xodimni tahrirlash' : 'Yangi xodim' }}</h2>
      <div><label for="st-n" class="label">Ism</label><input id="st-n" v-model="f.full_name" class="field" data-test="st-name" /></div>
      <div><label for="st-r" class="label">Rol</label><select id="st-r" v-model="f.role" class="field"><option value="kassir">Kassir</option><option value="omborchi">Omborchi</option></select></div>
      <div>
        <label for="st-p" class="label">PIN-kod (4 raqam){{ editing ? ' — bo‘sh qolsa, eskisi qoladi' : '' }}</label>
        <div class="flex gap-2"><input id="st-p" v-model="f.pin" class="field num" inputmode="numeric" maxlength="4" autocomplete="off" data-test="st-pin" /><button type="button" class="btn btn-ghost btn-sm" @click="randomPin">Tasodifiy</button></div>
      </div>
      <div><label for="st-ph" class="label">Telefon (ixtiyoriy)</label><input id="st-ph" v-model="f.phone" class="field num" inputmode="tel" placeholder="+998 90 123 45 67" /></div>
      <div><label for="st-d" class="label">Eng katta chegirma, %</label><input id="st-d" v-model="f.max_discount_pct" class="field num" inputmode="numeric" /></div>
      <label v-if="editing" class="flex min-h-[44px] items-center gap-3"><input v-model="f.active" type="checkbox" class="h-5 w-5" /> Ishlayapti (o‘chirilsa, kassaga kira olmaydi)</label>
      <div class="flex flex-wrap gap-2 sm:col-span-2">
        <button type="submit" class="btn btn-primary btn-sm gap-2" :disabled="busy" data-test="st-save"><span v-if="busy" class="spinner" aria-hidden="true" />Saqlash</button>
        <button type="button" class="btn btn-ghost btn-sm" @click="formOpen = false">Yopish</button>
      </div>
      <div class="sm:col-span-2"><Notice :ok="ok" :error="err" /></div>
    </form>

    <div class="mt-4">
      <StateBox :loading="loading" :error="error" :empty="!rows.length" empty-text="Xodimlar hali yo‘q. Kassada yoki shu yerda qo‘shing." @retry="load">
        <ul class="divide-y divide-line rounded-2xl border border-line bg-card">
          <li v-for="s in rows" :key="s.id" class="flex flex-wrap items-center gap-x-4 gap-y-1 px-4 py-3" :class="s.active ? '' : 'opacity-60'">
            <span class="min-w-0 flex-1"><span class="block truncate font-semibold">{{ s.full_name }}</span><span class="num block text-xs text-mute">{{ s.phone || '—' }} · chegirma {{ s.max_discount_pct }}% · {{ formatDateTime(s.updated_at) }}</span></span>
            <span class="rounded-md bg-line/70 px-2 py-0.5 text-xs font-bold">{{ ROLE_LABEL[s.role] ?? s.role }}</span>
            <span v-if="!s.active" class="rounded-md bg-danger-soft px-2 py-0.5 text-xs font-bold text-danger">O‘chirilgan</span>
            <button v-if="s.role !== 'egasi'" type="button" class="btn btn-ghost btn-sm" @click="openEdit(s)">Tahrirlash</button>
            <span v-else class="text-xs text-mute">PIN kassada</span>
          </li>
        </ul>
      </StateBox>
    </div>
  </div>
</template>
