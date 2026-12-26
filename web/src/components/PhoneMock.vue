<script setup lang="ts">
import { uz } from '../i18n/uz'
const m = uz.mock.phone
</script>
<template>
  <div class="w-[150px] rounded-[26px] border-[5px] border-[#1d1d21] bg-[#09090B] p-3 text-[#F4F4F5] shadow-2xl shadow-black/40 sm:w-[170px]" aria-hidden="true">
    <div class="mx-auto mb-3 h-1 w-10 rounded-full bg-white/15"></div>
    <p class="text-[11px] font-bold">{{ m.title }}</p>
    <div class="mt-2 rounded-xl bg-[#121215] p-2.5">
      <p class="text-[9px] text-[#A1A1AA]">{{ m.sales }}</p>
      <p class="num text-[17px] font-extrabold leading-tight">{{ m.salesValue }}</p>
      <svg viewBox="0 0 100 28" class="mt-1 w-full"><path d="M0 22 L14 18 L28 20 L42 11 L56 14 L70 6 L84 9 L100 2" fill="none" stroke="#10B981" stroke-width="2" stroke-linejoin="round" stroke-linecap="round"/></svg>
    </div>
    <p class="mt-2 text-[9px] font-semibold text-[#A1A1AA]">{{ m.low }}</p>
    <ul class="mt-1 space-y-1">
      <li v-for="l in m.lowItems" :key="l" class="rounded-md bg-[#121215] px-2 py-1.5 text-[9.5px]">{{ l }}</li>
    </ul>
    <p class="mt-3 flex items-center gap-1 text-[9px] font-semibold text-[#34D399]"><span class="h-1.5 w-1.5 rounded-full bg-[#10B981]"></span>{{ m.synced }}</p>
  </div>
</template>
