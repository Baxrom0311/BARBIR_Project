<script setup lang="ts">
import { nextTick, onMounted, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useHead } from '@unhead/vue'
import { uz } from '../i18n/uz'
import { api, mapAuthError } from '../lib/api'
import { checkSession, safeNext, session } from '../lib/session'
import { formatUzPhone, isValidUzPhone, phoneToWire } from '../lib/validation'
import AuthShell from '../components/AuthShell.vue'
import PasswordField from '../components/PasswordField.vue'

const a = uz.auth
const router = useRouter()
const route = useRoute()
// After login: back to the kassa onboarding page when it sent us here, else the cabinet.
const next = safeNext(route.query.next)
const signupLink = next === '/kabinet' ? '/royxat' : { path: '/royxat', query: { next } }
useHead({ title: `${a.meta.login} — ${uz.brand}`, meta: [{ name: 'robots', content: 'noindex' }], link: [{ rel: 'canonical', href: 'https://baribiz.uz/kirish' }] })

const phone = ref('+998 ')
const password = ref('')
const busy = ref(false)
const error = ref('')
const errField = ref<'phone' | 'password' | null>(null)
const phoneEl = ref<HTMLInputElement | null>(null)
const passEl = ref<InstanceType<typeof PasswordField> | null>(null)

onMounted(async () => {
  await checkSession()
  if (session.status === 'in') router.replace(next)
})

function onPhone(e: Event) {
  phone.value = formatUzPhone((e.target as HTMLInputElement).value)
  ;(e.target as HTMLInputElement).value = phone.value
}

async function fail(msg: string, field: 'phone' | 'password' | null) {
  error.value = msg
  errField.value = field
  await nextTick()
  if (field === 'phone') phoneEl.value?.focus()
  else if (field === 'password') passEl.value?.focus()
  else document.getElementById('login-error')?.focus()
}

async function submit() {
  if (busy.value) return
  error.value = ''
  if (!isValidUzPhone(phone.value)) return fail(a.err.phoneInvalid, 'phone')
  if (!password.value) return fail(a.err.invalid_credentials, 'password')
  busy.value = true
  try {
    await api.login({ phone: phoneToWire(phone.value), password: password.value })
    password.value = ''
    session.status = 'in'
    await router.push(next)
  } catch (e) {
    const m = mapAuthError(e)
    password.value = ''
    await fail(m.message, m.field === 'store' ? null : m.field)
  } finally {
    busy.value = false
  }
}
</script>
<template>
  <AuthShell :title="a.loginTitle" :lead="a.loginLead">
    <form class="space-y-4" novalidate @submit.prevent="submit">
      <div v-if="error" id="login-error" class="alert" role="alert" tabindex="-1">{{ error }}</div>
      <div>
        <label for="phone" class="label">{{ a.phone }}</label>
        <input id="phone" ref="phoneEl" :value="phone" type="tel" inputmode="tel" autocomplete="tel" class="field num" :aria-invalid="errField === 'phone' ? 'true' : undefined" placeholder="+998 90 123 45 67" @input="onPhone" />
      </div>
      <PasswordField id="password" ref="passEl" v-model="password" :label="a.password" autocomplete="current-password" :invalid="errField === 'password'" />
      <button type="submit" class="btn btn-primary w-full gap-2" :disabled="busy" :aria-busy="busy">
        <span v-if="busy" class="spinner" aria-hidden="true" />{{ busy ? a.sending : a.loginBtn }}
      </button>
    </form>
    <template #foot>{{ a.loginNoAccount }} <RouterLink :to="signupLink" class="font-bold text-brand-ink underline">{{ a.loginToSignup }}</RouterLink></template>
  </AuthShell>
</template>
