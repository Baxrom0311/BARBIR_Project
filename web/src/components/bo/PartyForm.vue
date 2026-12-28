<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { bo, failMessage, SAVED_NOTE, shell, type Party, type PartyInput } from '../../lib/backoffice'
import Notice from './Notice.vue'

// Create (no party) or edit a customer / supplier profile. Saving writes ONE customer_upsert / supplier_upsert event:
// an edit sends only the fields that changed, so a kassa's offline edit of another field is never undone. The balance
// is never edited here (it moves only through payments and debts).
const props = defineProps<{ kind: 'suppliers' | 'customers'; party?: Party | null }>()
const emit = defineEmits<{ (e: 'saved', p: Party): void; (e: 'cancel'): void }>()
const isSupplier = computed(() => props.kind === 'suppliers')
const f = reactive({ name: '', phone: '', notes: '', deadline_at: '' })
const busy = ref(false)
const ok = ref('')
const err = ref('')

function fill(p?: Party | null) {
  Object.assign(f, { name: p?.name ?? '', phone: p?.phone ?? '', notes: p?.notes ?? '', deadline_at: p?.deadline_at ?? '' })
}
fill(props.party)
watch(() => props.party, (p) => fill(p))

/** 9 digits after +998 (any spacing), or empty. */
function phoneOk(v: string): boolean {
  const d = v.replace(/\D/g, '')
  return d === '' || d.length === 9 || (d.length === 12 && d.startsWith('998'))
}

function build(): PartyInput | string {
  const name = f.name.trim()
  if (name.length < 2) return 'Nomini kiriting (kamida 2 belgi).'
  if (!phoneOk(f.phone)) return 'Telefon raqam noto‘g‘ri. Format: +998 90 123 45 67.'
  if (f.notes.trim().length > 300) return 'Izoh juda uzun (300 belgigacha).'
  const all: PartyInput = { name, phone: f.phone.trim(), notes: f.notes.trim() }
  if (isSupplier.value) all.deadline_at = f.deadline_at
  const p = props.party
  if (!p) return all
  const out: PartyInput = { expected_updated_at: p.profile_updated_at }
  if (name !== p.name) out.name = name
  if (all.phone !== p.phone) out.phone = all.phone
  if (all.notes !== p.notes) out.notes = all.notes
  if (isSupplier.value && f.deadline_at !== p.deadline_at) out.deadline_at = f.deadline_at
  return out
}

async function submit() {
  ok.value = ''
  err.value = ''
  const body = build()
  if (typeof body === 'string') { err.value = body; return }
  if (props.party && Object.keys(body).length === 1) { ok.value = 'O‘zgarish yo‘q.'; return }
  busy.value = true
  try {
    const api = bo(shell.shopId)
    const r = props.party ? await api.updateParty(props.kind, props.party.id, body) : await api.createParty(props.kind, body)
    ok.value = SAVED_NOTE
    emit('saved', r.party)
    if (!props.party) fill(null)
  } catch (e) {
    err.value = failMessage(e)
  } finally {
    busy.value = false
  }
}
</script>
<template>
  <form class="rounded-2xl border border-line bg-card p-4" novalidate data-test="party-form" @submit.prevent="submit">
    <h2 class="font-extrabold">{{ party ? 'Ma’lumotlarni tahrirlash' : isSupplier ? 'Yangi ta’minotchi' : 'Yangi mijoz' }}</h2>
    <label for="pf-name" class="label mt-3">{{ isSupplier ? 'Nomi' : 'F.I.Sh.' }}</label>
    <input id="pf-name" v-model="f.name" class="field" maxlength="80" data-test="pf-name" />
    <label for="pf-phone" class="label mt-3">Telefon (ixtiyoriy)</label>
    <input id="pf-phone" v-model="f.phone" class="field num" inputmode="tel" placeholder="+998 90 123 45 67" data-test="pf-phone" />
    <template v-if="isSupplier">
      <label for="pf-dl" class="label mt-3">To‘lov muddati (ixtiyoriy)</label>
      <div class="flex gap-2">
        <input id="pf-dl" v-model="f.deadline_at" type="date" class="field num" data-test="pf-deadline" />
        <button v-if="f.deadline_at" type="button" class="btn btn-ghost btn-sm" @click="f.deadline_at = ''">Olib tashlash</button>
      </div>
    </template>
    <label for="pf-notes" class="label mt-3">Izoh (ixtiyoriy)</label>
    <textarea id="pf-notes" v-model="f.notes" class="field min-h-[72px]" maxlength="300" data-test="pf-notes" />
    <div class="mt-3 flex flex-wrap gap-2">
      <button type="submit" class="btn btn-primary btn-sm gap-2" :disabled="busy" data-test="pf-save"><span v-if="busy" class="spinner" aria-hidden="true" />Saqlash</button>
      <button v-if="!party" type="button" class="btn btn-ghost btn-sm" @click="emit('cancel')">Yopish</button>
    </div>
    <Notice :ok="ok" :error="err" />
  </form>
</template>
