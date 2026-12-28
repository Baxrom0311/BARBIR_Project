<script setup lang="ts">
import { onMounted, ref, watch } from 'vue'
import { bo, failMessage, shell, shiftBadge, type Shift } from '../../lib/backoffice'
import { formatDateTime, formatSom } from '../../lib/format'
import StateBox from '../../components/bo/StateBox.vue'

const status = ref('')
const rows = ref<Shift[]>([])
const cursor = ref<string | null>(null)
const loading = ref(true)
const more = ref(false)
const error = ref('')

async function load(append = false) {
  if (append) more.value = true
  else loading.value = true
  error.value = ''
  try {
    const r = await bo(shell.shopId).shifts({ status: status.value, limit: 50, cursor: append ? cursor.value : undefined })
    rows.value = append ? [...rows.value, ...r.shifts] : r.shifts
    cursor.value = r.next_cursor
  } catch (e) {
    error.value = failMessage(e)
  } finally {
    loading.value = false
    more.value = false
  }
}
watch(status, () => load())
onMounted(() => load())
</script>
<template>
  <div>
    <h1 class="text-2xl font-extrabold tracking-tight sm:text-3xl">Smenalar</h1>
    <p class="mt-1 text-sm text-mute">Smena kassada ochiladi va yopiladi (Z-hisobot). Bu yerda natijani ko‘rib, naqdni qabul qilasiz.</p>
    <div class="mt-4 max-w-xs">
      <label for="sh-st" class="label">Holat</label>
      <select id="sh-st" v-model="status" class="field">
        <option value="">Hammasi</option><option value="open">Ochiq</option><option value="pending">Naqd qabul qilinmagan</option>
        <option value="attention">Diqqat talab qiladi</option><option value="closed">Yopilgan</option>
      </select>
    </div>
    <div class="mt-4">
      <StateBox :loading="loading" :error="rows.length ? '' : error" :empty="!rows.length" empty-text="Smenalar yo‘q." @retry="load()">
        <ul class="divide-y divide-line rounded-2xl border border-line bg-card">
          <li v-for="s in rows" :key="s.id">
            <RouterLink :to="{ path: '/kabinet/smena', query: { id: s.id } }" class="flex flex-wrap items-center gap-x-4 gap-y-1 px-4 py-3 hover:bg-line/30" data-test="shift-row">
              <span class="num w-20 font-bold">№ {{ s.shift_number }}</span>
              <span class="min-w-0 flex-1"><span class="block truncate font-semibold">{{ s.cashier_name }}<span v-if="s.kassa_no" class="text-mute"> · Kassa {{ s.kassa_no }}</span></span>
                <span class="num block text-xs text-mute">{{ formatDateTime(s.opened_at) }} — {{ s.closed_at ? formatDateTime(s.closed_at) : '…' }}</span></span>
              <span class="rounded-md px-2 py-0.5 text-xs font-bold" :class="shiftBadge(s).cls">{{ shiftBadge(s).text }}</span>
              <span v-if="s.cash_diff" class="num text-sm font-bold" :class="s.cash_diff < 0 ? 'text-danger' : 'text-warn'">Farq {{ formatSom(s.cash_diff) }}</span>
              <span class="num font-extrabold">{{ formatSom(s.total_cash_sales + s.total_card_sales + s.total_debt_sales) }}</span>
            </RouterLink>
          </li>
        </ul>
        <button v-if="cursor" type="button" class="btn btn-ghost btn-sm mt-3" :disabled="more" @click="load(true)">{{ more ? 'Yuklanmoqda…' : 'Yana ko‘rsatish' }}</button>
        <p v-if="error" class="alert mt-3" role="alert">{{ error }}</p>
      </StateBox>
    </div>
  </div>
</template>
