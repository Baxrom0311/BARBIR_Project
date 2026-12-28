<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { api, errorText, type AuditEntry } from '../lib/api'
import { dt } from '../lib/format'

const tenant = ref('')
const actor = ref('')
const action = ref('')
const entries = ref<AuditEntry[]>([])
const loading = ref(false)
const more = ref(false)
const error = ref('')

async function load(append = false) {
  loading.value = true
  error.value = ''
  try {
    const before = append && entries.value.length ? entries.value[entries.value.length - 1].id : undefined
    const res = await api.audit({ tenant: tenant.value.trim(), actor: actor.value.trim(), action: action.value.trim(), before_id: before })
    entries.value = append ? [...entries.value, ...res.entries] : res.entries
    more.value = res.entries.length === 100
  } catch (e) {
    error.value = errorText(e)
  } finally {
    loading.value = false
  }
}
onMounted(() => load())
</script>

<template>
  <div class="space-y-4">
    <h1 class="h1">Audit jurnali</h1>
    <p class="text-sm text-mute">Har bir admin amali shu yerda (o'chirib yoki o'zgartirib bo'lmaydi).</p>
    <form class="card grid gap-3 sm:grid-cols-4" @submit.prevent="load()">
      <div>
        <label class="label" for="a-t">Mijoz ID</label>
        <input id="a-t" v-model="tenant" class="field" placeholder="lic-… yoki trial-…" />
      </div>
      <div>
        <label class="label" for="a-a">Kim</label>
        <input id="a-a" v-model="actor" class="field" placeholder="admin:email yoki token" />
      </div>
      <div>
        <label class="label" for="a-x">Amal</label>
        <input id="a-x" v-model="action" class="field" placeholder="tenant.update" />
      </div>
      <button class="btn btn-primary self-end" :disabled="loading">Qidirish</button>
    </form>
    <p v-if="error" class="alert-box" role="alert">{{ error }}</p>
    <div class="card overflow-x-auto p-0">
      <table class="tbl min-w-[760px]">
        <thead><tr><th>#</th><th>Vaqt</th><th>Kim</th><th>Amal</th><th>Mijoz</th><th>Tafsilot</th></tr></thead>
        <tbody>
          <tr v-if="!entries.length"><td colspan="6" class="py-6 text-center text-mute">{{ loading ? 'Yuklanmoqda…' : "Yozuv yo'q." }}</td></tr>
          <tr v-for="e in entries" :key="e.id">
            <td class="tnum text-xs text-mute">{{ e.id }}</td>
            <td class="whitespace-nowrap">{{ dt(e.at) }}</td>
            <td class="text-xs">{{ e.actor }}</td>
            <td class="font-mono text-xs">{{ e.action }}</td>
            <td>
              <RouterLink v-if="e.tenant_id" :to="`/mijozlar/${encodeURIComponent(e.tenant_id)}`" class="font-mono text-xs text-brand-ink underline">{{ e.tenant_id }}</RouterLink>
            </td>
            <td><code class="break-all text-xs text-mute">{{ JSON.stringify(e.details) }}</code></td>
          </tr>
        </tbody>
      </table>
    </div>
    <button v-if="more" class="btn btn-ghost" :disabled="loading" @click="load(true)">Yana yuklash</button>
  </div>
</template>
