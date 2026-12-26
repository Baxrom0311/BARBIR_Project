<script setup lang="ts">
import { ref } from 'vue'
import { uz } from '../i18n/uz'
defineProps<{ id: string; label: string; autocomplete: 'new-password' | 'current-password'; invalid?: boolean; describedby?: string }>()
const model = defineModel<string>({ required: true })
const shown = ref(false)
const input = ref<HTMLInputElement | null>(null)
defineExpose({ focus: () => input.value?.focus() })
</script>
<template>
  <div>
    <label :for="id" class="label">{{ label }}</label>
    <div class="relative">
      <input :id="id" ref="input" v-model="model" :type="shown ? 'text' : 'password'" class="field pr-24" :autocomplete="autocomplete" :aria-invalid="invalid ? 'true' : undefined" :aria-describedby="describedby" autocapitalize="off" spellcheck="false" />
      <button type="button" class="absolute right-1 top-1 min-h-[44px] rounded-lg px-3 text-sm font-bold text-brand-ink" :aria-pressed="shown" @click="shown = !shown">{{ shown ? uz.auth.hide : uz.auth.show }}</button>
    </div>
  </div>
</template>
