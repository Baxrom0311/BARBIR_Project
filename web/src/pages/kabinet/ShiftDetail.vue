<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { useRoute } from 'vue-router'
import { bo, failMessage, SAVED_NOTE, shell, shiftBadge, type Shift } from '../../lib/backoffice'
import { formatDateTime, formatQty, formatSom, parseIntInput } from '../../lib/format'
import StateBox from '../../components/bo/StateBox.vue'
import Notice from '../../components/bo/Notice.vue'

const route = useRoute()
const s = ref<Shift | null>(null)
const loading = ref(true)
const error = ref('')
const OP: Record<string, string> = { in: 'Kirim', out: 'Chiqim', transfer_out: 'Inkassatsiya', transfer_in: 'Qabul' }
const ACTION: Record<string, string> = { remove: 'Qator o‘chirildi', decrease: 'Miqdor kamaytirildi', clear: 'Savat tozalandi', cancel: 'Chek bekor qilindi' }

async function load() {
  loading.value = true
  error.value = ''
  try {
    s.value = await bo(shell.shopId).shift(String(route.query.id ?? ''))
    cash.value = s.value.actual_cash != null ? String(s.value.actual_cash) : String(s.value.expected_cash)
  } catch (e) {
    error.value = failMessage(e)
  } finally {
    loading.value = false
  }
}
onMounted(load)

const cash = ref('')
const busy = ref(false)
const ok = ref('')
const err = ref('')
async function accept() {
  ok.value = ''
  err.value = ''
  const n = parseIntInput(cash.value)
  if (n === null || n < 0) { err.value = 'Qabul qilingan summani kiriting.'; return }
  busy.value = true
  try {
    const v = await bo(shell.shopId).acceptShift(s.value!.id, n)
    s.value = { ...s.value!, ...v }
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
    <RouterLink to="/kabinet/smenalar" class="text-sm font-semibold text-mute hover:text-ink">← Smenalar</RouterLink>
    <div class="mt-3">
      <StateBox :loading="loading" :error="error" @retry="load">
        <template v-if="s">
          <div class="flex flex-wrap items-center gap-3">
            <h1 class="num text-2xl font-extrabold tracking-tight">Smena № {{ s.shift_number }}</h1>
            <span class="rounded-md px-2 py-1 text-sm font-bold" :class="shiftBadge(s).cls">{{ shiftBadge(s).text }}</span>
          </div>
          <p class="num mt-1 text-mute">{{ s.cashier_name }}<span v-if="s.kassa_no"> · Kassa {{ s.kassa_no }}</span> · {{ formatDateTime(s.opened_at) }} — {{ s.closed_at ? formatDateTime(s.closed_at) : 'ochiq' }}</p>

          <div class="mt-4 grid gap-4 lg:grid-cols-3">
            <dl class="num space-y-1 rounded-2xl border border-line bg-card p-4 text-sm lg:col-span-2">
              <h2 class="mb-2 font-sans text-base font-extrabold">Z-hisobot</h2>
              <div class="flex justify-between"><dt>Cheklar soni</dt><dd>{{ s.total_sales_count }}</dd></div>
              <div class="flex justify-between"><dt>Naqd savdo</dt><dd>{{ formatSom(s.total_cash_sales) }}</dd></div>
              <div class="flex justify-between"><dt>Karta</dt><dd>{{ formatSom(s.total_card_sales) }}</dd></div>
              <div class="flex justify-between"><dt>Nasiya</dt><dd>{{ formatSom(s.total_debt_sales) }}</dd></div>
              <div class="flex justify-between"><dt>Vozvrat</dt><dd>{{ formatSom(s.total_refunds) }}</dd></div>
              <div class="flex justify-between font-bold"><dt>Sof foyda</dt><dd>{{ formatSom(s.net_profit) }}</dd></div>
              <div class="mt-2 border-t border-line pt-2" />
              <div class="flex justify-between"><dt>Boshlang‘ich naqd</dt><dd>{{ formatSom(s.opening_cash) }}</dd></div>
              <div class="flex justify-between"><dt>Kutilgan naqd</dt><dd>{{ formatSom(s.expected_cash) }}</dd></div>
              <div class="flex justify-between"><dt>Sanalgan naqd</dt><dd>{{ s.actual_cash != null ? formatSom(s.actual_cash) : (s.counted ? '—' : 'sanalmagan') }}</dd></div>
              <div class="flex justify-between font-bold" :class="(s.cash_diff ?? 0) < 0 ? 'text-danger' : (s.cash_diff ?? 0) > 0 ? 'text-warn' : ''"><dt>Farq</dt><dd data-test="diff">{{ s.cash_diff != null ? formatSom(s.cash_diff) : '—' }}</dd></div>
              <p v-if="s.cash_diff_reason" class="font-sans text-mute">Sabab: {{ s.cash_diff_reason }}</p>
              <p v-if="s.close_kind === 'forced'" class="font-sans text-warn">Smenani {{ s.closed_by || 'egasi' }} majburan yopgan.</p>
            </dl>
            <div class="rounded-2xl border border-line bg-card p-4">
              <h2 class="font-extrabold">Naqdni qabul qilish</h2>
              <template v-if="s.status === 'closed' && s.handover_status === 'pending'">
                <form novalidate data-test="accept-form" @submit.prevent="accept">
                  <label for="acc" class="label mt-3">Qo‘lga olingan summa</label>
                  <input id="acc" v-model="cash" class="field num" inputmode="numeric" />
                  <button type="submit" class="btn btn-primary btn-sm mt-3 w-full gap-2" :disabled="busy"><span v-if="busy" class="spinner" aria-hidden="true" />Qabul qildim</button>
                </form>
              </template>
              <p v-else-if="s.handover_status === 'accepted'" class="num mt-2 text-sm">{{ formatSom(s.handover_cash) }} — {{ s.handover_by }} ({{ formatDateTime(s.handover_at) }})</p>
              <p v-else class="mt-2 text-sm text-mute">Smena yopilgandan keyin qabul qilinadi.</p>
              <Notice :ok="ok" :error="err" />
            </div>
          </div>

          <div class="mt-4 grid gap-4 lg:grid-cols-2">
            <div class="rounded-2xl border border-line bg-card p-4">
              <h2 class="font-extrabold">Kassa pul harakatlari</h2>
              <p v-if="!s.cash_ops?.length" class="mt-2 text-sm text-mute">Yo‘q.</p>
              <ul v-else class="mt-2 divide-y divide-line">
                <li v-for="o in s.cash_ops" :key="o.id" class="flex flex-wrap justify-between gap-2 py-2 text-sm">
                  <span><span class="font-semibold">{{ OP[o.kind] ?? o.kind }}</span><span class="text-mute"> · {{ o.reason }}<span v-if="o.note"> · {{ o.note }}</span></span></span>
                  <span class="num font-bold">{{ formatSom(o.amount_uzs) }}</span>
                </li>
              </ul>
            </div>
            <div class="rounded-2xl border border-line bg-card p-4">
              <h2 class="font-extrabold">Savatdan olib tashlanganlar</h2>
              <p class="text-xs text-mute">To‘lovdan oldin chekdan o‘chirilgan tovarlar (nazorat uchun).</p>
              <p v-if="!s.cart_removals?.length" class="mt-2 text-sm text-mute">Yo‘q.</p>
              <ul v-else class="mt-2 divide-y divide-line" data-test="removals">
                <li v-for="c in s.cart_removals" :key="c.id" class="flex flex-wrap justify-between gap-2 py-2 text-sm">
                  <span><span class="font-semibold">{{ c.product_name }}</span><span class="text-mute"> · {{ ACTION[c.action] ?? c.action }} · {{ c.cashier_name }} · {{ formatDateTime(c.created_at) }}</span></span>
                  <span class="num">{{ formatQty(c.qty_base, c.unit) }} · {{ formatSom(c.amount) }}</span>
                </li>
              </ul>
            </div>
          </div>
        </template>
      </StateBox>
    </div>
  </div>
</template>
