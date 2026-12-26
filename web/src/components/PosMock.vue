<script setup lang="ts">
import { uz } from '../i18n/uz'
const m = uz.mock.pos
</script>
<template>
  <div class="overflow-hidden rounded-2xl border border-[#10B981]/30 bg-[#09090B] ring-1 ring-[#10B981]/10 text-[#F4F4F5] shadow-[0_30px_80px_-20px_rgba(16,185,129,.35)]" role="img" :aria-label="uz.mock.caption">
    <div class="flex">
      <div class="hidden w-12 shrink-0 flex-col items-center gap-3 bg-black py-3 sm:flex" aria-hidden="true">
        <span class="h-7 w-7 rounded-md bg-[#10B981]"></span>
        <span class="h-6 w-6 rounded-md bg-white/10"></span>
        <span class="h-6 w-6 rounded-md bg-white/10"></span>
        <span class="h-6 w-6 rounded-md bg-white/10"></span>
      </div>
      <div class="min-w-0 flex-1" aria-hidden="true">
        <div class="flex items-center gap-2 border-b border-white/10 px-3 py-2 text-[11px]">
          <span class="font-bold">{{ m.title }}</span>
          <span class="ml-2 flex-1 truncate rounded-md bg-white/5 px-2 py-1 text-[#A1A1AA]">{{ m.scan }}</span>
          <span class="flex items-center gap-1 rounded-full bg-[#10B981]/15 px-2 py-0.5 font-semibold text-[#34D399]"><span class="h-1.5 w-1.5 rounded-full bg-[#10B981]"></span>{{ m.offline }}</span>
        </div>
        <div class="relative px-3 pt-2" style="--scan-h:128px">
          <div class="num grid grid-cols-[1fr_auto_auto_auto] gap-x-3 pb-1 text-[10px] text-[#A1A1AA]">
            <span v-for="c in m.cols" :key="c" :class="c !== m.cols[0] ? 'text-right' : ''">{{ c }}</span>
          </div>
          <div v-for="(r, i) in m.rows" :key="i" class="num grid grid-cols-[1fr_auto_auto_auto] gap-x-3 border-t border-white/10 py-2 text-[12px]">
            <span class="truncate font-semibold">{{ r[0] }}</span>
            <span class="text-right">{{ r[1] }}</span>
            <span class="text-right text-[#A1A1AA]">{{ r[2] }}</span>
            <span class="text-right font-bold">{{ r[3] }}</span>
          </div>
          <span class="scanline pointer-events-none absolute inset-x-3 top-8 h-px bg-[#10B981] shadow-[0_0_12px_2px_rgba(16,185,129,.7)]"></span>
        </div>
        <div class="mt-2 flex items-center justify-between gap-3 border-t border-white/10 bg-[#121215] px-3 py-3">
          <div>
            <p class="text-[10px] text-[#A1A1AA]">{{ m.total }}</p>
            <p class="num text-2xl font-extrabold leading-none">{{ m.totalValue }} <span class="text-xs font-semibold text-[#A1A1AA]">so‘m</span></p>
          </div>
          <span class="rounded-lg bg-[#10B981] px-5 py-2.5 text-sm font-extrabold text-[#04130d]">{{ m.pay }}</span>
        </div>
      </div>
    </div>
  </div>
</template>
