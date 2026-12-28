<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { api, ApiError, errorText, type TotpSetup } from '../lib/api'
import { ready, session, setMe } from '../lib/session'

const router = useRouter()
const route = useRoute()

const email = ref('')
const password = ref('')
const code = ref('')
const needCode = ref(false)
const busy = ref(false)
const error = ref('')
const setup = ref<TotpSetup | null>(null)
const setupCode = ref('')

// Signed in but TOTP not enrolled while the server requires it: show the enrolment step.
const enrol = computed(() => !!session.me && session.me.totp_required && !session.me.totp_enabled)

function goNext() {
  const next = typeof route.query.next === 'string' && route.query.next.startsWith('/') ? route.query.next : '/'
  void router.replace(next)
}

onMounted(() => {
  if (ready()) goNext()
})

async function submit() {
  error.value = ''
  if (!email.value.trim() || !password.value) {
    error.value = 'Email va parolni kiriting.'
    return
  }
  busy.value = true
  try {
    const res = await api.login({ email: email.value.trim(), password: password.value, totp_code: needCode.value ? code.value.trim() : undefined })
    setMe(res.admin)
    password.value = ''
    code.value = ''
    if (ready(res.admin)) goNext()
  } catch (e) {
    if (e instanceof ApiError && e.code === 'totp_required') {
      needCode.value = true
    } else {
      error.value = errorText(e)
    }
  } finally {
    busy.value = false
  }
}

async function startSetup() {
  error.value = ''
  busy.value = true
  try {
    setup.value = await api.totpSetup()
  } catch (e) {
    error.value = errorText(e)
  } finally {
    busy.value = false
  }
}

async function verify() {
  error.value = ''
  busy.value = true
  try {
    const res = await api.totpVerify(setupCode.value.trim())
    setMe(res.admin)
    goNext()
  } catch (e) {
    error.value = errorText(e)
  } finally {
    busy.value = false
  }
}

async function cancel() {
  try { await api.logout() } catch { /* ignore */ }
  setMe(null)
  setup.value = null
}
</script>

<template>
  <div class="grid min-h-screen place-items-center px-4 py-10">
    <div class="w-full max-w-[420px]">
      <div class="mb-6 flex items-center gap-2 text-lg font-extrabold">
        <span class="grid h-9 w-9 place-items-center rounded-xl bg-brand text-black">B</span>
        Bari Biz! <span class="text-brand">Admin</span>
      </div>

      <div v-if="enrol" class="card" data-test="totp-enrol">
        <h1 class="h1">Ikki bosqichli himoya</h1>
        <p class="mt-2 text-sm text-mute">
          Admin panelga kirish uchun telefoningizdagi autentifikator ilovasini (Google Authenticator, Authy va h.k.)
          ulang. Har kirishda ilova ko'rsatgan 6 xonali kod so'raladi.
        </p>
        <div v-if="!setup" class="mt-4">
          <button class="btn btn-primary w-full" :disabled="busy" @click="startSetup">
            <span v-if="busy" class="spinner" />Boshlash
          </button>
        </div>
        <form v-else class="mt-4 space-y-4" @submit.prevent="verify">
          <img
            v-if="setup.qr_png_base64"
            :src="'data:image/png;base64,' + setup.qr_png_base64"
            alt="TOTP QR kodi"
            class="mx-auto h-52 w-52 rounded-xl bg-white p-2"
          />
          <div>
            <div class="label">Yoki kalitni qo'lda kiriting</div>
            <code class="block break-all rounded-xl bg-canvas p-3 font-mono text-sm" data-test="totp-secret">{{ setup.secret }}</code>
          </div>
          <div>
            <label class="label" for="setup-code">Ilovadagi kod</label>
            <input id="setup-code" v-model="setupCode" class="field tnum tracking-[0.3em]" inputmode="numeric" autocomplete="one-time-code" maxlength="7" required />
          </div>
          <button class="btn btn-primary w-full" :disabled="busy || setupCode.trim().length < 6">
            <span v-if="busy" class="spinner" />Tasdiqlash
          </button>
        </form>
        <p v-if="error" class="alert-box mt-4" role="alert">{{ error }}</p>
        <button class="btn btn-ghost mt-3 w-full" @click="cancel">Chiqish</button>
      </div>

      <form v-else class="card space-y-4" data-test="login-form" @submit.prevent="submit">
        <h1 class="h1">Kirish</h1>
        <div>
          <label class="label" for="email">Email</label>
          <input id="email" v-model="email" class="field" type="email" autocomplete="username" :disabled="needCode" required />
        </div>
        <div>
          <label class="label" for="password">Parol</label>
          <input id="password" v-model="password" class="field" type="password" autocomplete="current-password" :disabled="needCode" required />
        </div>
        <div v-if="needCode">
          <label class="label" for="code">Autentifikator kodi</label>
          <input id="code" v-model="code" class="field tnum tracking-[0.3em]" inputmode="numeric" autocomplete="one-time-code" maxlength="7" required />
          <p class="mt-1 text-xs text-mute">Ilovadagi 6 xonali kod (har 30 soniyada yangilanadi).</p>
        </div>
        <p v-if="error" class="alert-box" role="alert">{{ error }}</p>
        <button class="btn btn-primary w-full" :disabled="busy">
          <span v-if="busy" class="spinner" />{{ needCode ? 'Tasdiqlash' : 'Kirish' }}
        </button>
        <button v-if="needCode" type="button" class="btn btn-ghost w-full" @click="needCode = false; code = ''">Orqaga</button>
      </form>
    </div>
  </div>
</template>
