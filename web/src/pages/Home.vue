<script setup lang="ts">
import { useHead } from '@unhead/vue'
import { uz as t } from '../i18n/uz'
import { KASSA_DOWNLOAD_PAGE, SITE_URL } from '../config'
import PosMock from '../components/PosMock.vue'
import PhoneMock from '../components/PhoneMock.vue'

useHead({
  title: t.meta.title,
  meta: [
    { name: 'description', content: t.meta.description },
    { property: 'og:type', content: 'website' },
    { property: 'og:locale', content: 'uz_UZ' },
    { property: 'og:site_name', content: t.brand },
    { property: 'og:title', content: t.meta.ogTitle },
    { property: 'og:description', content: t.meta.description },
    { property: 'og:url', content: SITE_URL },
    { name: 'twitter:card', content: 'summary' },
    { name: 'twitter:title', content: t.meta.ogTitle },
    { name: 'twitter:description', content: t.meta.description },
  ],
  link: [{ rel: 'canonical', href: SITE_URL }],
})
</script>

<template>
  <!-- Hero -->
  <section class="relative overflow-hidden">
    <div class="pointer-events-none absolute inset-x-0 top-0 h-72 bg-gradient-to-b from-brand-soft to-transparent opacity-70" aria-hidden="true"></div>
    <div class="wrap grid gap-10 pb-14 pt-10 lg:grid-cols-[1fr_1.1fr] lg:items-center lg:gap-12 lg:pb-20 lg:pt-16">
      <div>
        <p class="mb-4 inline-flex items-center gap-2 rounded-full border border-line bg-card px-3 py-1 text-sm font-bold text-brand-ink"><span class="h-2 w-2 rounded-full bg-brand" aria-hidden="true"></span>{{ t.hero.eyebrow }}</p>
        <h1 class="text-[2.35rem] font-extrabold leading-[1.02] tracking-[-0.035em] sm:text-6xl">{{ t.hero.title }}</h1>
        <p class="mt-5 max-w-xl text-lg leading-relaxed text-mute">{{ t.hero.lead }}</p>
        <div class="mt-8 flex flex-col gap-3 sm:flex-row">
          <RouterLink to="/royxat" class="btn btn-primary">{{ t.hero.primary }}</RouterLink>
          <RouterLink to="/#imkoniyatlar" class="btn btn-ghost">{{ t.hero.secondary }}</RouterLink>
        </div>
        <p class="mt-4 text-sm text-mute">{{ t.hero.note }} <RouterLink :to="KASSA_DOWNLOAD_PAGE" class="font-bold text-brand-ink underline" data-test="hero-download">{{ t.hero.download }}</RouterLink></p>
        <ul class="mt-8 grid gap-3 sm:grid-cols-3">
          <li v-for="c in t.hero.proofs" :key="c.title" class="rounded-xl border border-line bg-card p-3.5">
            <p class="flex items-center gap-2 text-[15px] font-extrabold"><svg class="shrink-0" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="rgb(var(--c-brand-ink))" stroke-width="3" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12.5l4.5 4.5L19 7"/></svg>{{ c.title }}</p>
            <p class="mt-1 text-sm leading-snug text-mute">{{ c.text }}</p>
          </li>
        </ul>
      </div>
      <figure class="flex flex-col">
        <PosMock />
        <div class="relative z-10 -mt-6 ml-auto mr-3 sm:mr-6"><PhoneMock /></div>
        <figcaption class="sr-only">{{ t.mock.caption }}</figcaption>
      </figure>
    </div>
  </section>

  <!-- Problem -> solution -->
  <section class="bg-night text-[#F4F4F5]" aria-labelledby="muammo">
    <div class="wrap py-14 sm:py-20">
      <h2 id="muammo" class="h2 max-w-2xl">{{ t.problems.title }}</h2>
      <ul class="mt-10 grid gap-px overflow-hidden rounded-2xl bg-white/10 md:grid-cols-3">
        <li v-for="p in t.problems.items" :key="p.solution" class="bg-night p-6 sm:p-7">
          <p class="text-sm text-[#A1A1AA] line-through decoration-[#A1A1AA]/60">{{ p.problem }}</p>
          <h3 class="mt-3 text-xl font-extrabold text-[#34D399]">{{ p.solution }}</h3>
          <p class="mt-2 leading-relaxed text-[#D4D4D8]">{{ p.text }}</p>
        </li>
      </ul>
    </div>
  </section>

  <!-- Audience -->
  <section class="wrap py-16 sm:py-24" aria-labelledby="kim">
    <h2 id="kim" class="h2 max-w-2xl">{{ t.audience.title }}</h2>
    <p class="mt-3 max-w-xl text-mute">{{ t.audience.lead }}</p>
    <ul class="mt-10 grid gap-5 md:grid-cols-3">
      <li v-for="a in t.audience.items" :key="a.title" class="rounded-2xl border border-line bg-card p-6">
        <h3 class="text-xl font-extrabold">{{ a.title }}</h3>
        <p class="mt-2 leading-relaxed text-mute">{{ a.text }}</p>
      </li>
    </ul>
  </section>

  <!-- Offline first -->
  <section class="bg-night text-[#F4F4F5]" aria-labelledby="oflayn">
    <div class="wrap py-14 sm:py-20">
      <h2 id="oflayn" class="h2 max-w-2xl">{{ t.offline.title }}</h2>
      <p class="mt-3 max-w-xl text-[#D4D4D8]">{{ t.offline.lead }}</p>
      <ol class="mt-10 grid items-stretch gap-3 md:grid-cols-[1fr_auto_1fr_auto_1fr]">
        <template v-for="(s, i) in t.offline.steps" :key="s.title">
          <li class="rounded-2xl border border-white/10 bg-[#121215] p-6">
            <span class="num font-mono text-sm font-bold text-[#34D399]">{{ i + 1 }}</span>
            <h3 class="mt-1 text-xl font-extrabold">{{ s.title }}</h3>
            <p class="mt-2 leading-relaxed text-[#D4D4D8]">{{ s.text }}</p>
          </li>
          <li v-if="i < t.offline.steps.length - 1" class="grid place-items-center text-[#34D399]" aria-hidden="true">
            <svg class="rotate-90 md:rotate-0" width="40" height="24" viewBox="0 0 40 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2 12h34M28 4l8 8-8 8"/></svg>
          </li>
        </template>
      </ol>
      <p class="mt-6 text-sm text-[#A1A1AA]">{{ t.offline.note }}</p>
    </div>
  </section>

  <!-- Comparison -->
  <section class="wrap py-16 sm:py-24" aria-labelledby="farq">
    <h2 id="farq" class="h2 max-w-2xl">{{ t.compare.title }}</h2>
    <p class="mt-3 max-w-xl text-mute">{{ t.compare.lead }}</p>
    <div class="mt-8 overflow-x-auto rounded-2xl border border-line bg-card">
      <table class="w-full min-w-[520px] border-collapse text-left">
        <thead>
          <tr class="border-b border-line">
            <th scope="col" class="p-4"><span class="sr-only">&nbsp;</span></th>
            <th scope="col" class="p-4 text-sm font-bold text-mute">{{ t.compare.colA }}</th>
            <th scope="col" class="bg-brand-soft p-4 text-sm font-extrabold text-brand-ink">{{ t.compare.colB }}</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="r in t.compare.rows" :key="r.what" class="border-b border-line last:border-0">
            <th scope="row" class="p-4 font-bold">{{ r.what }}</th>
            <td class="p-4 text-mute">{{ r.a }}</td>
            <td class="bg-brand-soft p-4 font-semibold">{{ r.b }}</td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>

  <!-- Features -->
  <section id="imkoniyatlar" class="wrap pb-16 sm:pb-24" aria-labelledby="imk">
    <h2 id="imk" class="h2 max-w-2xl">{{ t.groups.title }}</h2>
    <p class="mt-3 max-w-xl text-mute">{{ t.groups.lead }}</p>
    <div class="mt-10 grid gap-5 md:grid-cols-2">
      <article v-for="g in t.groups.items" :key="g.title" class="rounded-2xl border border-line bg-card p-6 sm:p-7">
        <h3 class="text-xl font-extrabold">{{ g.title }}</h3>
        <ul class="mt-4 space-y-2.5">
          <li v-for="pt in g.points" :key="pt" class="flex gap-2 leading-snug">
            <svg class="mt-1 shrink-0" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="rgb(var(--c-brand-ink))" stroke-width="3" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12.5l4.5 4.5L19 7"/></svg>{{ pt }}
          </li>
        </ul>
      </article>
    </div>

    <div class="mt-12 rounded-2xl border border-dashed border-line bg-card p-6 sm:p-8">
      <h3 class="text-xl font-extrabold">{{ t.soon.title }}</h3>
      <p class="mt-1 text-mute">{{ t.soon.lead }}</p>
      <ul class="mt-5 flex flex-wrap gap-2">
        <li v-for="s in t.soon.items" :key="s" class="flex items-center gap-2 rounded-full border border-line px-4 py-2 text-[15px] font-semibold">
          {{ s }}
          <span class="rounded-full bg-brand-soft px-2 py-0.5 text-xs font-bold text-brand-ink">{{ t.soon.badge }}</span>
        </li>
      </ul>
    </div>
  </section>

  <!-- How -->
  <section id="qanday" class="bg-card" aria-labelledby="qan">
    <div class="wrap py-14 sm:py-20">
      <h2 id="qan" class="h2">{{ t.how.title }}</h2>
      <ol class="mt-10 grid gap-8 md:grid-cols-3">
        <li v-for="(s, i) in t.how.steps" :key="s.title" class="flex gap-4 md:block">
          <span class="num grid h-12 w-12 shrink-0 place-items-center rounded-full bg-brand font-mono text-xl font-extrabold text-[#04130d]">{{ i + 1 }}</span>
          <div>
            <h3 class="text-xl font-extrabold md:mt-5">{{ s.title }}</h3>
            <p class="mt-2 leading-relaxed text-mute">{{ s.text }}</p>
          </div>
        </li>
      </ol>
    </div>
  </section>

  <!-- Plans -->
  <section id="tariflar" class="wrap py-16 sm:py-24" aria-labelledby="tar">
    <h2 id="tar" class="h2">{{ t.plans.title }}</h2>
    <p class="mt-3 max-w-xl text-mute">{{ t.plans.lead }}</p>
    <div class="mt-10 grid gap-5 lg:grid-cols-3">
      <article v-for="p in t.plans.items" :key="p.name" class="flex flex-col rounded-2xl p-6 sm:p-7" :class="p.featured ? 'border-2 border-brand bg-card' : 'border border-line bg-card'">
        <div class="flex items-center justify-between gap-3">
          <h3 class="text-2xl font-extrabold">{{ p.name }}</h3>
          <span class="rounded-full px-3 py-1 text-xs font-bold" :class="p.featured ? 'bg-brand text-[#04130d]' : 'bg-brand-soft text-brand-ink'">{{ p.tag }}</span>
        </div>
        <p class="mt-1 text-mute">{{ p.text }}</p>
        <ul class="mt-5 flex-1 space-y-2">
          <li v-for="pt in p.points" :key="pt" class="flex gap-2">
            <svg class="mt-1 shrink-0" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="rgb(var(--c-brand-ink))" stroke-width="3" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12.5l4.5 4.5L19 7"/></svg>{{ pt }}
          </li>
        </ul>
        <p class="mt-6 border-t border-line pt-4 font-bold text-mute">{{ t.plans.price }}</p>
        <RouterLink v-if="p.featured" to="/royxat" class="btn btn-primary mt-4">{{ p.cta }}</RouterLink>
      </article>
    </div>
  </section>

  <!-- FAQ -->
  <section id="savollar" class="wrap pb-16 sm:pb-24" aria-labelledby="faq">
    <h2 id="faq" class="h2">{{ t.faq.title }}</h2>
    <div class="mt-8 max-w-3xl divide-y divide-line border-y border-line">
      <details v-for="f in t.faq.items" :key="f.q" class="group py-1">
        <summary class="flex min-h-[56px] cursor-pointer list-none items-center justify-between gap-4 text-lg font-bold [&::-webkit-details-marker]:hidden">
          {{ f.q }}
          <svg class="shrink-0 transition-transform group-open:rotate-45" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
        </summary>
        <p class="pb-5 leading-relaxed text-mute">{{ f.a }}</p>
      </details>
    </div>
  </section>

  <!-- Final CTA -->
  <section class="bg-night text-[#F4F4F5]">
    <div class="wrap flex flex-col items-start gap-6 py-14 sm:flex-row sm:items-center sm:justify-between">
      <div>
        <h2 class="h2">{{ t.cta.title }}</h2>
        <p class="mt-2 text-[#D4D4D8]">{{ t.cta.text }}</p>
      </div>
      <div class="flex shrink-0 flex-col gap-3 sm:flex-row">
        <RouterLink to="/royxat" class="btn btn-primary">{{ t.cta.button }}</RouterLink>
        <RouterLink :to="KASSA_DOWNLOAD_PAGE" class="btn border border-white/20 text-[#F4F4F5] hover:border-white/50" data-test="cta-download">{{ t.cta.download }}</RouterLink>
      </div>
    </div>
  </section>

  <!-- Sticky mobile CTA -->
  <div class="h-20 md:hidden" aria-hidden="true"></div>
  <div class="fixed inset-x-0 bottom-0 z-30 border-t border-line bg-card/95 px-4 py-3 backdrop-blur md:hidden" style="padding-bottom: max(0.75rem, env(safe-area-inset-bottom))">
    <RouterLink to="/royxat" class="btn btn-primary w-full">{{ t.cta.sticky }}</RouterLink>
  </div>
</template>
