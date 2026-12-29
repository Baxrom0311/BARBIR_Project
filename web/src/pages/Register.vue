<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useHead } from '@unhead/vue'
import { uz } from '../i18n/uz'
import { legalLive } from '../legal'
import { api, mapAuthError } from '../lib/api'
import { safeNext, session } from '../lib/session'
import { formatUzPhone, isValidPassword, isValidUzPhone, passwordStrength, phoneToWire, STORE_NAME_MAX } from '../lib/validation'
import AuthShell from '../components/AuthShell.vue'
import PasswordField from '../components/PasswordField.vue'

const a = uz.auth
const router = useRouter()
const route = useRoute()
// After signup: back to the kassa onboarding page when it sent us here, else the cabinet.
const next = safeNext(route.query.next)
const loginLink = next === '/kabinet' ? '/kirish' : { path: '/kirish', query: { next } }
useHead({ title: `${a.meta.signup} — ${uz.brand}`, meta: [{ name: 'robots', content: 'noindex' }], link: [{ rel: 'canonical', href: 'https://baribiz.uz/royxat' }] })

const store = ref('')
const phone = ref('+998 ')
const password = ref('')
const repeat = ref('')
const agreed = ref(false)
const busy = ref(false)
const consentEl = ref<HTMLInputElement | null>(null)
const error = ref('')
type F = 'store' | 'phone' | 'password' | 'repeat' | 'consent' | null
const errField = ref<F>(null)
const storeEl = ref<HTMLInputElement | null>(null)
const phoneEl = ref<HTMLInputElement | null>(null)
const passEl = ref<InstanceType<typeof PasswordField> | null>(null)
const repEl = ref<InstanceType<typeof PasswordField> | null>(null)

const strength = computed(() => passwordStrength(password.value))
const tone = ['bg-danger', 'bg-danger', 'bg-warn', 'bg-brand']

function onPhone(e: Event) {
  phone.value = formatUzPhone((e.target as HTMLInputElement).value)
  ;(e.target as HTMLInputElement).value = phone.value
}

async function fail(msg: string, field: F) {
  error.value = msg
  errField.value = field
  await nextTick()
  if (field === 'store') storeEl.value?.focus()
  else if (field === 'phone') phoneEl.value?.focus()
  else if (field === 'password') passEl.value?.focus()
  else if (field === 'repeat') repEl.value?.focus()
  else if (field === 'consent') consentEl.value?.focus()
  else document.getElementById('reg-error')?.focus()
}

async function submit() {
  if (busy.value) return
  error.value = ''
  const name = store.value.trim()
  if (!name) return fail(a.err.storeNameEmpty, 'store')
  if (name.length > STORE_NAME_MAX) return fail(a.err.storeNameLong, 'store')
  if (!isValidUzPhone(phone.value)) return fail(a.err.phoneInvalid, 'phone')
  if (!isValidPassword(password.value)) return fail(a.err.passwordShort, 'password')
  if (password.value !== repeat.value) return fail(a.err.passwordMismatch, 'repeat')
  if (legalLive && !agreed.value) return fail(a.err.consentRequired, 'consent')
  busy.value = true
  try {
    await api.register({ phone: phoneToWire(phone.value), password: password.value, store_name: name })
    password.value = ''
    repeat.value = ''
    session.status = 'in'
    // A new account sets up its shop first (wizard); the kassa onboarding page keeps priority when it sent us here.
    await router.push(next === '/kabinet' ? '/kabinet/boshlash?yangi=1' : next)
  } catch (e) {
    const m = mapAuthError(e)
    await fail(m.message, m.field)
  } finally {
    busy.value = false
  }
}
</script>
<template>
  <AuthShell :title="a.signupTitle" :lead="a.signupLead">
    <form class="space-y-4" novalidate @submit.prevent="submit">
      <div v-if="error" id="reg-error" class="alert" role="alert" tabindex="-1">{{ error }}</div>
      <div>
        <label for="store" class="label">{{ a.storeName }}</label>
        <input id="store" ref="storeEl" v-model="store" type="text" autocomplete="organization" :maxlength="STORE_NAME_MAX + 20" class="field" :placeholder="a.storeNamePh" :aria-invalid="errField === 'store' ? 'true' : undefined" />
      </div>
      <div>
        <label for="phone" class="label">{{ a.phone }}</label>
        <input id="phone" ref="phoneEl" :value="phone" type="tel" inputmode="tel" autocomplete="tel" class="field num" aria-describedby="phone-hint" :aria-invalid="errField === 'phone' ? 'true' : undefined" placeholder="+998 90 123 45 67" @input="onPhone" />
        <p id="phone-hint" class="mt-1.5 text-sm text-mute">{{ a.phoneHint }}. {{ a.smsNote }}</p>
      </div>
      <div>
        <PasswordField id="password" ref="passEl" v-model="password" :label="a.password" autocomplete="new-password" describedby="pw-hint" :invalid="errField === 'password'" />
        <div id="pw-hint" class="mt-2">
          <div class="flex gap-1" role="img" :aria-label="`${a.strengthLabel}: ${a.strength[strength]}`">
            <span v-for="i in 3" :key="i" class="h-1.5 flex-1 rounded-full" :class="password && strength >= i ? tone[strength] : 'bg-line'" />
          </div>
          <p class="mt-1.5 text-sm text-mute"><template v-if="password"><span class="font-bold text-ink">{{ a.strength[strength] }}.</span> </template>{{ a.strengthTip }}</p>
        </div>
      </div>
      <PasswordField id="repeat" ref="repEl" v-model="repeat" :label="a.passwordRepeat" autocomplete="new-password" :invalid="errField === 'repeat'" />
      <div v-if="legalLive" class="flex items-start gap-3">
        <input id="agree" ref="consentEl" v-model="agreed" type="checkbox" required class="mt-0.5 h-6 w-6 shrink-0 accent-[rgb(var(--c-brand-ink))]" :aria-invalid="errField === 'consent' ? 'true' : undefined" />
        <label for="agree" class="text-sm leading-6">
          <RouterLink to="/shartlar" target="_blank" class="font-bold text-brand-ink underline">{{ a.agreeTerms }}</RouterLink> {{ a.agreeAnd }}
          <RouterLink to="/maxfiylik" target="_blank" class="font-bold text-brand-ink underline">{{ a.agreePrivacy }}</RouterLink> {{ a.agreePost }}
        </label>
      </div>
      <p v-else class="text-sm text-mute">{{ a.consentPre }} <RouterLink to="/shartlar" class="font-bold text-brand-ink underline">{{ a.consentLink }}</RouterLink> {{ a.consentAnd }} <RouterLink to="/maxfiylik" class="font-bold text-brand-ink underline">{{ a.consentLink2 }}</RouterLink> {{ a.consentPost }}</p>
      <button type="submit" class="btn btn-primary w-full gap-2" :disabled="busy" :aria-busy="busy">
        <span v-if="busy" class="spinner" aria-hidden="true" />{{ busy ? a.sending : a.signupBtn }}
      </button>
    </form>
    <template #foot>{{ a.signupHave }} <RouterLink :to="loginLink" class="font-bold text-brand-ink underline">{{ a.signupToLogin }}</RouterLink></template>
  </AuthShell>
</template>
