<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { bo, failMessage, shell, type Party } from '../../lib/backoffice'
import { formatDateTime, formatSom } from '../../lib/format'
import StateBox from '../../components/bo/StateBox.vue'
import PartyForm from '../../components/bo/PartyForm.vue'

const route = useRoute()
const router = useRouter()
const tab = ref<'suppliers' | 'customers'>(route.query.tab === 'customers' ? 'customers' : 'suppliers')
watch(tab, (t) => router.replace({ query: { tab: t } }))
const adding = ref(false)
watch(tab, () => { adding.value = false })
function added(p: Party) {
  adding.value = false
  router.push({ path: '/kabinet/hamkor', query: { tur: tab.value, id: p.id } })
}
const rows = ref<Party[]>([])
const q = ref('')
const loading = ref(true)
const error = ref('')

async function load() {
  loading.value = true
  error.value = ''
  try {
    const api = bo(shell.shopId)
    rows.value = tab.value === 'suppliers' ? (await api.suppliers()).suppliers : (await api.customers()).customers
  } catch (e) {
    error.value = failMessage(e)
  } finally {
    loading.value = false
  }
}
watch(tab, load)
onMounted(load)
const shown = computed(() => {
  const s = q.value.trim().toLowerCase()
  return s ? rows.value.filter((r) => r.name.toLowerCase().includes(s) || r.phone.includes(s)) : rows.value
})
const total = computed(() => rows.value.reduce((a, r) => a + Math.max(0, r.balance_uzs), 0))
</script>
<template>
  <div>
    <h1 class="text-2xl font-extrabold tracking-tight sm:text-3xl">Hamkorlar</h1>
    <div class="mt-4 flex flex-wrap items-center gap-3">
      <div class="flex gap-1 rounded-xl border border-line bg-card p-1" role="tablist" aria-label="Hamkorlar">
        <button type="button" role="tab" :aria-selected="tab === 'suppliers'" class="min-h-[40px] rounded-lg px-3 text-sm font-bold" :class="tab === 'suppliers' ? 'bg-brand text-[#04130d]' : 'text-mute'" @click="tab = 'suppliers'">Ta’minotchilar</button>
        <button type="button" role="tab" :aria-selected="tab === 'customers'" class="min-h-[40px] rounded-lg px-3 text-sm font-bold" :class="tab === 'customers' ? 'bg-brand text-[#04130d]' : 'text-mute'" data-test="tab-customers" @click="tab = 'customers'">Mijozlar (nasiya)</button>
      </div>
      <input v-model="q" type="search" class="field max-w-xs" placeholder="Ism yoki telefon" aria-label="Qidirish" />
      <button v-if="!adding" type="button" class="btn btn-primary btn-sm" data-test="new-party" @click="adding = true">+ {{ tab === 'suppliers' ? 'Yangi ta’minotchi' : 'Yangi mijoz' }}</button>
    </div>
    <div v-if="adding" class="mt-4 max-w-lg">
      <PartyForm :kind="tab" @saved="added" @cancel="adding = false" />
    </div>
    <p class="num mt-3 text-sm text-mute">{{ tab === 'suppliers' ? 'Ta’minotchilarga jami qarz' : 'Mijozlarning jami qarzi' }}: <span class="font-extrabold text-ink" data-test="total">{{ formatSom(total) }}</span></p>
    <p class="mt-1 text-xs text-mute">Hamkor kassada (kirim yoki nasiya sotuvida) yoki shu yerda qo‘shiladi. O‘zgarishlar kassalarga internet orqali yetib boradi.</p>
    <div class="mt-4">
      <StateBox :loading="loading" :error="error" :empty="!shown.length" :empty-text="tab === 'suppliers' ? 'Ta’minotchilar yo‘q.' : 'Nasiya mijozlari yo‘q.'" @retry="load">
        <ul class="divide-y divide-line rounded-2xl border border-line bg-card">
          <li v-for="p in shown" :key="p.id">
            <RouterLink :to="{ path: '/kabinet/hamkor', query: { tur: tab, id: p.id } }" class="flex flex-wrap items-center gap-x-4 gap-y-1 px-4 py-3 hover:bg-line/30" data-test="party-row">
              <span class="min-w-0 flex-1"><span class="block truncate font-semibold">{{ p.name }}</span><span class="num block text-xs text-mute">{{ p.phone || 'telefon yo‘q' }}<span v-if="p.last_tx_at"> · {{ formatDateTime(p.last_tx_at) }}</span></span></span>
              <span class="num font-extrabold" :class="p.balance_uzs > 0 ? 'text-warn' : 'text-mute'">{{ formatSom(p.balance_uzs) }}</span>
            </RouterLink>
          </li>
        </ul>
      </StateBox>
    </div>
  </div>
</template>
