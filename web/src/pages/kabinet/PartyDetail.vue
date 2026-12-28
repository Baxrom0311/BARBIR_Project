<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import { useRoute } from 'vue-router'
import { bo, failMessage, SAVED_NOTE, shell, type LedgerLine, type Party } from '../../lib/backoffice'
import { formatDateTime, formatDelta, formatSom, paymentLabel, parseIntInput } from '../../lib/format'
import StateBox from '../../components/bo/StateBox.vue'
import Notice from '../../components/bo/Notice.vue'
import PartyForm from '../../components/bo/PartyForm.vue'

const route = useRoute()
const kind = computed<'suppliers' | 'customers'>(() => (route.query.tur === 'customers' ? 'customers' : 'suppliers'))
const party = ref<Party | null>(null)
const ledger = ref<LedgerLine[]>([])
const loading = ref(true)
const error = ref('')
const TX: Record<string, string> = { debt: 'Qarz', payment: 'To‘lov', advance: 'Avans', intake: 'Kirim' }

async function load() {
  loading.value = true
  error.value = ''
  try {
    const r = await bo(shell.shopId).party(kind.value, String(route.query.id ?? ''))
    party.value = r.party
    ledger.value = r.ledger
  } catch (e) {
    error.value = failMessage(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)
function onEdited(p: Party) {
  party.value = p
}

const pay = reactive({ amount: '', method: 'cash', note: '' })
const busy = ref(false)
const ok = ref('')
const err = ref('')
async function submit() {
  ok.value = ''
  err.value = ''
  const n = parseIntInput(pay.amount)
  if (n === null || n <= 0) { err.value = 'Summani kiriting.'; return }
  if (kind.value === 'customers' && party.value && n > party.value.balance_uzs) { err.value = 'To‘lov qarzdan katta bo‘lishi mumkin emas.'; return }
  busy.value = true
  try {
    const r = await bo(shell.shopId).pay(kind.value, party.value!.id, { amount_uzs: n, note: pay.note.trim(), ...(kind.value === 'customers' ? { payment_method: pay.method } : {}) })
    party.value = r.party
    ledger.value = r.ledger
    pay.amount = ''
    pay.note = ''
    ok.value = SAVED_NOTE
  } catch (e) {
    err.value = failMessage(e)
  } finally {
    busy.value = false
  }
}
</script>
<template>
  <div>
    <RouterLink :to="`/kabinet/hamkorlar?tab=${kind}`" class="text-sm font-semibold text-mute hover:text-ink">← Hamkorlar</RouterLink>
    <div class="mt-3">
      <StateBox :loading="loading" :error="error" @retry="load">
        <template v-if="party">
          <h1 class="text-2xl font-extrabold tracking-tight">{{ party.name }}</h1>
          <p class="num text-mute">{{ party.phone || 'Telefon yo‘q' }}</p>
          <p v-if="kind === 'suppliers' && party.deadline_at" class="num text-sm font-semibold text-warn" data-test="deadline">To‘lov muddati: {{ party.deadline_at }}</p>
          <p v-if="party.notes" class="text-sm text-mute" data-test="notes">{{ party.notes }}</p>
          <div class="mt-4 grid gap-4 lg:grid-cols-3">
            <div class="space-y-4">
              <div class="rounded-2xl border border-line bg-card p-4">
                <p class="text-sm font-semibold text-mute">{{ kind === 'suppliers' ? 'Ta’minotchiga qarzimiz' : 'Mijoz qarzi' }}</p>
                <p class="num mt-1 text-2xl font-extrabold" :class="party.balance_uzs > 0 ? 'text-warn' : ''" data-test="balance">{{ formatSom(party.balance_uzs) }}</p>
              </div>
              <form class="rounded-2xl border border-line bg-card p-4" novalidate data-test="pay-form" @submit.prevent="submit">
                <h2 class="font-extrabold">{{ kind === 'suppliers' ? 'Ta’minotchiga to‘lov' : 'Qarz to‘lovini qabul qilish' }}</h2>
                <label for="pay-a" class="label mt-3">Summa (so‘m)</label>
                <input id="pay-a" v-model="pay.amount" class="field num" inputmode="numeric" data-test="amount" />
                <template v-if="kind === 'customers'">
                  <label for="pay-m" class="label mt-3">To‘lov turi</label>
                  <select id="pay-m" v-model="pay.method" class="field"><option value="cash">Naqd</option><option value="card">Karta</option></select>
                </template>
                <label for="pay-n" class="label mt-3">Izoh (ixtiyoriy)</label>
                <input id="pay-n" v-model="pay.note" class="field" />
                <button type="submit" class="btn btn-primary btn-sm mt-3 w-full gap-2" :disabled="busy" data-test="pay-save"><span v-if="busy" class="spinner" aria-hidden="true" />Saqlash</button>
                <Notice :ok="ok" :error="err" />
              </form>
              <PartyForm :kind="kind" :party="party" @saved="onEdited" />
            </div>
            <div class="rounded-2xl border border-line bg-card p-4 lg:col-span-2">
              <h2 class="font-extrabold">Tarix</h2>
              <p v-if="!ledger.length" class="mt-2 text-sm text-mute">Yozuvlar yo‘q.</p>
              <ul v-else class="mt-2 divide-y divide-line">
                <li v-for="l in ledger" :key="l.id" class="flex flex-wrap items-center gap-x-4 gap-y-1 py-2">
                  <span class="rounded-md bg-line/70 px-2 py-0.5 text-xs font-bold">{{ TX[l.tx_type] ?? l.tx_type }}</span>
                  <span class="num text-sm text-mute">{{ formatDateTime(l.created_at) }}</span>
                  <span class="min-w-0 flex-1 truncate text-sm">{{ l.note }}<span v-if="l.payment_method" class="text-mute"> · {{ paymentLabel(l.payment_method) }}</span><span v-if="l.created_by" class="text-mute"> · {{ l.created_by }}</span></span>
                  <span class="num font-bold">{{ formatSom(l.amount_uzs) }}</span>
                  <span class="num w-28 text-right text-sm" :class="l.delta_uzs > 0 ? 'text-warn' : 'text-brand-ink'">{{ formatDelta(l.delta_uzs) }}</span>
                </li>
              </ul>
            </div>
          </div>
        </template>
      </StateBox>
    </div>
  </div>
</template>
