<script setup lang="ts">
import { computed } from 'vue'
import { useHead } from '@unhead/vue'
import { uz } from '../i18n/uz'
import { CONTACT, SITE_URL } from '../config'
import { DOCS, getLegalDoc } from '../legal'
import { versionDate } from '../legal/engine'
import { LEGAL_VERSION } from '../legal/operator'

const props = defineProps<{ slug: 'shartlar' | 'maxfiylik' }>()
const t = uz.legal
const meta = computed(() => DOCS[props.slug])
const doc = computed(() => getLegalDoc(props.slug))
const other = computed(() => (props.slug === 'shartlar' ? 'maxfiylik' : 'shartlar'))

const contact = computed(() => {
  if (CONTACT.email) return { label: CONTACT.email, href: 'mailto:' + CONTACT.email }
  if (CONTACT.telegram) return { label: CONTACT.telegram, href: 'https://t.me/' + CONTACT.telegram.replace('@', '') }
  if (CONTACT.phone) return { label: CONTACT.phone, href: 'tel:' + CONTACT.phone }
  return null
})

function print() { if (typeof window !== 'undefined') window.print() }

useHead(() => ({
  title: `${meta.value.title} — ${uz.brand}`,
  meta: doc.value ? [] : [{ name: 'robots', content: 'noindex' }],
  link: [{ rel: 'canonical', href: `${SITE_URL}${props.slug}` }],
}))
</script>

<template>
  <section v-if="!doc" class="wrap grid min-h-[55vh] content-center py-16">
    <div class="w-full max-w-lg">
      <div class="rounded-t-2xl border border-b-0 border-line bg-card p-6 sm:p-8">
        <h1 class="text-3xl font-extrabold tracking-tight">{{ meta.title }}</h1>
        <p class="mt-4 text-lg">{{ t.pending }}</p>
        <p class="mt-2 text-mute">
          <template v-if="contact">{{ t.pendingAsk }} <a :href="contact.href" class="font-bold text-brand-ink underline">{{ contact.label }}</a></template>
          <template v-else>{{ t.pendingNoContact }}</template>
        </p>
        <RouterLink to="/" class="btn btn-ghost mt-6 w-fit">{{ t.back }}</RouterLink>
      </div>
      <div class="tape-edge" aria-hidden="true" />
    </div>
  </section>

  <div v-else class="wrap py-8 sm:py-12 lg:grid lg:grid-cols-[15rem_minmax(0,1fr)] lg:gap-12">
    <aside class="print:hidden">
      <details class="rounded-xl border border-line bg-card lg:hidden">
        <summary class="flex min-h-[48px] cursor-pointer items-center px-4 font-bold">{{ t.toc }}</summary>
        <ol class="space-y-0.5 px-2 pb-3">
          <li v-for="s in doc.sections" :key="s.id"><a :href="'#' + s.id" class="flex min-h-[44px] items-center rounded-lg px-2 text-[15px] hover:text-brand-ink"><span class="num w-7 shrink-0 text-mute">{{ s.n }}.</span>{{ s.title }}</a></li>
        </ol>
      </details>
      <nav class="sticky top-24 hidden lg:block" :aria-label="t.toc">
        <p class="mb-3 font-extrabold">{{ t.toc }}</p>
        <ol class="max-h-[calc(100vh-9rem)] space-y-0.5 overflow-y-auto border-l border-line">
          <li v-for="s in doc.sections" :key="s.id"><a :href="'#' + s.id" class="flex gap-2 py-1.5 pl-3 pr-2 text-sm text-mute hover:text-ink"><span class="num w-6 shrink-0">{{ s.n }}.</span><span>{{ s.title }}</span></a></li>
        </ol>
      </nav>
    </aside>

    <article class="legal-doc mt-6 min-w-0 lg:mt-0">
      <header class="border-b border-line pb-6">
        <h1 class="text-[1.75rem] font-extrabold leading-tight tracking-tight sm:text-4xl">{{ doc.title }}</h1>
        <p class="num mt-3 text-sm text-mute">{{ t.updated }}: <time class="whitespace-nowrap">{{ versionDate(LEGAL_VERSION) }}</time>. {{ t.version }}: <span class="whitespace-nowrap">{{ LEGAL_VERSION }}</span>.</p>
        <button type="button" class="btn btn-ghost btn-sm mt-4 print:hidden" @click="print">{{ t.print }}</button>
      </header>

      <section v-for="s in doc.sections" :id="s.id" :key="s.id" :aria-labelledby="s.id + '-h'" class="mt-9 max-w-[68ch]">
        <h2 :id="s.id + '-h'" class="group flex items-baseline gap-2 text-xl font-extrabold leading-snug tracking-tight sm:text-2xl">
          <span class="num text-brand-ink">{{ s.n }}.</span>
          <span>{{ s.title }}</span>
          <a :href="'#' + s.id" class="print:hidden inline-grid min-h-[28px] min-w-[28px] place-items-center text-mute" :aria-label="`${t.anchor}: ${s.title}`">#</a>
        </h2>
        <template v-for="(b, i) in s.blocks" :key="i">
          <p v-if="b.t === 'p'" class="mt-3 text-base leading-7" :class="b.num ? 'grid grid-cols-[2.75rem_minmax(0,1fr)]' : ''">
            <span v-if="b.num" class="num text-sm leading-7 text-mute">{{ b.num }}</span>
            <span>
              <template v-for="(g, j) in b.seg" :key="j">
                <strong v-if="g.k === 'b'">{{ g.x }}</strong>
                <RouterLink v-else-if="g.k === 'a'" :to="g.href!" class="font-bold text-brand-ink underline">{{ g.x }}</RouterLink>
                <template v-else>{{ g.x }}</template>
              </template>
            </span>
          </p>
          <ul v-else-if="b.t === 'ul'" class="mt-3 list-disc space-y-1.5 pl-6 text-base leading-7 marker:text-brand-ink">
            <li v-for="(it, k) in b.items" :key="k">
              <template v-for="(g, j) in it" :key="j"><strong v-if="g.k === 'b'">{{ g.x }}</strong><template v-else>{{ g.x }}</template></template>
            </li>
          </ul>
          <div v-else class="mt-4 overflow-x-auto rounded-xl border border-line" role="region" tabindex="0" :aria-label="t.tableScroll">
            <table class="w-full border-collapse text-left text-sm leading-6" :class="b.head.length > 2 ? 'min-w-[34rem]' : ''">
              <thead><tr><th v-for="h in b.head" :key="h" scope="col" class="border-b border-line bg-card px-3 py-2 font-extrabold">{{ h }}</th></tr></thead>
              <tbody>
                <tr v-for="(r, ri) in b.rows" :key="ri" class="border-b border-line last:border-0">
                  <td v-for="(c, ci) in r" :key="ci" class="px-3 py-2 align-top"><template v-for="(g, j) in c" :key="j"><strong v-if="g.k === 'b'">{{ g.x }}</strong><template v-else>{{ g.x }}</template></template></td>
                </tr>
              </tbody>
            </table>
          </div>
        </template>
      </section>

      <footer class="mt-12 max-w-[68ch] border-t border-line pt-5 print:hidden">
        <RouterLink :to="'/' + other" class="font-bold text-brand-ink underline">{{ t.otherDoc[props.slug] }}</RouterLink>
      </footer>
      <div class="tape-edge mt-8" aria-hidden="true" />
    </article>
  </div>
</template>
