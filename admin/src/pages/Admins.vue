<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import Badge from '../components/Badge.vue'
import { api, errorText, type AdminUser, type Role } from '../lib/api'
import { session } from '../lib/session'
import { ago, ROLE_LABEL } from '../lib/format'

const admins = ref<AdminUser[]>([])
const loading = ref(false)
const error = ref('')
const notice = ref('')
const form = reactive({ email: '', name: '', role: 'support' as Role, password: '' })
const creating = ref(false)

async function load() {
  loading.value = true
  error.value = ''
  try {
    admins.value = (await api.admins()).admins
  } catch (e) {
    error.value = errorText(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)

async function create() {
  error.value = ''
  notice.value = ''
  if (form.password.length < 12) { error.value = "Parol kamida 12 belgi bo'lsin."; return }
  creating.value = true
  try {
    const u = await api.createAdmin({ ...form, email: form.email.trim(), name: form.name.trim() })
    notice.value = `${u.email} qo'shildi. Parolni xavfsiz yo'l bilan bering: birinchi kirishda TOTP yoqiladi.`
    form.email = ''; form.name = ''; form.password = ''
    await load()
  } catch (e) {
    error.value = errorText(e)
  } finally {
    creating.value = false
  }
}

async function update(u: AdminUser, b: { role?: Role; disabled?: boolean; reset_totp?: boolean }, confirmText?: string) {
  if (confirmText && !window.confirm(confirmText)) return
  error.value = ''
  try {
    await api.updateAdmin(u.id, b)
    await load()
  } catch (e) {
    error.value = errorText(e)
  }
}
</script>

<template>
  <div class="space-y-4">
    <h1 class="h1">Adminlar</h1>
    <p v-if="error" class="alert-box" role="alert">{{ error }}</p>
    <p v-if="notice" class="ok-box" role="status">{{ notice }}</p>

    <div class="card overflow-x-auto p-0">
      <table class="tbl min-w-[760px]">
        <thead><tr><th>Admin</th><th>Rol</th><th>TOTP</th><th>Oxirgi kirish</th><th>Holat</th><th /></tr></thead>
        <tbody>
          <tr v-if="!admins.length"><td colspan="6" class="py-6 text-center text-mute">{{ loading ? 'Yuklanmoqda…' : "Admin yo'q." }}</td></tr>
          <tr v-for="u in admins" :key="u.id" :class="u.disabled ? 'opacity-60' : ''">
            <td><div class="font-semibold">{{ u.name || '—' }}</div><div class="text-xs text-mute">{{ u.email }}</div></td>
            <td>
              <select
                class="field max-w-[200px]"
                :value="u.role"
                :disabled="u.id === session.me?.id || u.disabled"
                :aria-label="`${u.email} roli`"
                @change="update(u, { role: ($event.target as HTMLSelectElement).value as Role })"
              >
                <option v-for="(label, code) in ROLE_LABEL" :key="code" :value="code">{{ label }}</option>
              </select>
            </td>
            <td><Badge :tone="u.totp_enabled ? 'ok' : 'warn'">{{ u.totp_enabled ? 'Yoqilgan' : "Yo'q" }}</Badge></td>
            <td class="text-xs">{{ ago(u.last_login_at) }}</td>
            <td><Badge :tone="u.disabled ? 'bad' : 'ok'">{{ u.disabled ? "O'chirilgan" : 'Faol' }}</Badge></td>
            <td class="whitespace-nowrap text-right">
              <template v-if="u.id !== session.me?.id">
                <button v-if="u.totp_enabled" class="btn btn-ghost btn-xs" @click="update(u, { reset_totp: true }, `${u.email}: TOTP qayta o'rnatilsinmi? Keyingi kirishda yangidan ulanadi.`)">TOTP reset</button>
                <button v-if="!u.disabled" class="btn btn-danger btn-xs ml-1" @click="update(u, { disabled: true }, `${u.email} o'chirilsinmi? Barcha sessiyalari tugaydi.`)">O'chirish</button>
                <button v-else class="btn btn-ghost btn-xs ml-1" @click="update(u, { disabled: false })">Yoqish</button>
              </template>
              <span v-else class="text-xs text-mute">Siz</span>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <form class="card grid gap-3 sm:grid-cols-2 lg:grid-cols-5" @submit.prevent="create">
      <h2 class="h2 sm:col-span-2 lg:col-span-5">Yangi admin</h2>
      <div>
        <label class="label" for="n-email">Email</label>
        <input id="n-email" v-model="form.email" class="field" type="email" required autocomplete="off" />
      </div>
      <div>
        <label class="label" for="n-name">Ism</label>
        <input id="n-name" v-model="form.name" class="field" maxlength="80" autocomplete="off" />
      </div>
      <div>
        <label class="label" for="n-role">Rol</label>
        <select id="n-role" v-model="form.role" class="field">
          <option v-for="(label, code) in ROLE_LABEL" :key="code" :value="code">{{ label }}</option>
        </select>
      </div>
      <div>
        <label class="label" for="n-pass">Vaqtinchalik parol</label>
        <input id="n-pass" v-model="form.password" class="field" type="password" minlength="12" maxlength="128" required autocomplete="new-password" />
      </div>
      <button class="btn btn-primary self-end" :disabled="creating"><span v-if="creating" class="spinner" />Qo'shish</button>
    </form>
  </div>
</template>
