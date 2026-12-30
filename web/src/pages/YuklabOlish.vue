<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { useHead } from '@unhead/vue'
import { uz } from '../i18n/uz'
import { CONTACT, KASSA_DOWNLOAD_URL, KASSA_MANIFEST_URL, SITE_URL } from '../config'
import { parseInstallerManifest, sizeLabel, type InstallerManifest } from '../lib/download'

// Kassa (Windows) download page. The installer and its manifest are deployed next to this page
// (/srv/baribiz-site/yuklab-olish/, see docs/ops/README.md); the page is prerendered and reads the manifest at runtime.
const title = 'Kassa dasturini yuklab olish'
useHead({
  title: `${title} — ${uz.brand}`,
  meta: [{ name: 'description', content: 'Bari Biz! kassa dasturi Windows 10/11 uchun: yuklab oling, o‘rnating va telefoningiz bilan QR-kod orqali ulang.' }],
  link: [{ rel: 'canonical', href: `${SITE_URL}yuklab-olish` }],
})

const manifest = ref<InstallerManifest | null>(null)
const manifestState = ref<'loading' | 'ready' | 'none'>('loading')
const copied = ref(false)
const hasContact = !!(CONTACT.phone || CONTACT.telegram)

onMounted(async () => {
  try {
    const res = await fetch(KASSA_MANIFEST_URL, { cache: 'no-store' })
    // A missing file may come back as the site's HTML fallback: parse strictly, anything else counts as "none".
    manifest.value = res.ok ? parseInstallerManifest(await res.text()) : null
  } catch {
    manifest.value = null
  }
  manifestState.value = manifest.value ? 'ready' : 'none'
})

async function copySha() {
  if (!manifest.value) return
  try {
    await navigator.clipboard.writeText(manifest.value.sha256)
    copied.value = true
    setTimeout(() => { copied.value = false }, 2000)
  } catch { /* clipboard blocked: the hash is selectable text */ }
}

const steps = [
  { title: 'Faylni yuklab oling', text: 'Yuqoridagi tugmani bosing va BariBiz-Setup.exe faylini kompyuterga saqlang.' },
  { title: 'O‘rnating', text: 'Faylni ochib, “Keyingi” va “O‘rnatish” tugmalarini bosing. Administrator huquqi kerak emas.' },
  { title: 'QR-kod chiqadi', text: 'Kassa birinchi marta ochilganda ekranda QR-kod va 6 belgili kod ko‘rinadi.' },
  { title: 'Telefonda skanerlang', text: 'Telefon kamerasi bilan QR-kodni skanerlang, hisobingizga kiring va kassani tasdiqlang. Kassa o‘zi ulanadi.' },
]
</script>

<template>
  <section class="wrap max-w-3xl py-10 sm:py-14">
    <h1 class="text-3xl font-extrabold tracking-tight sm:text-4xl">{{ title }}</h1>
    <p class="mt-3 text-lg leading-relaxed text-mute">Windows kompyuter yoki monoblok uchun kassa dasturi. Internet bo‘lmasa ham savdo qiladi.</p>

    <div class="mt-8 rounded-2xl border border-line bg-card p-5 sm:p-6">
      <a :href="KASSA_DOWNLOAD_URL" download class="btn btn-primary w-full gap-2 sm:w-auto" data-test="download">
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 4v11M7 10l5 5 5-5M5 20h14"/></svg>
        Yuklab olish (Windows)
      </a>
      <p v-if="manifestState === 'ready' && manifest" class="num mt-3 text-sm text-mute" data-test="version">
        Versiya {{ manifest.version }}<template v-if="manifest.size"> · {{ sizeLabel(manifest.size) }}</template>
      </p>

      <div v-if="manifestState === 'ready' && manifest" class="mt-5" data-test="sha">
        <p class="text-sm font-bold">SHA-256 nazorat yig‘indisi</p>
        <div class="mt-1 flex flex-wrap items-center gap-2">
          <code class="num min-w-0 break-all rounded-lg bg-canvas px-3 py-2 font-mono text-xs sm:text-sm">{{ manifest.sha256 }}</code>
          <button type="button" class="btn btn-ghost btn-sm" @click="copySha">{{ copied ? 'Nusxalandi' : 'Nusxalash' }}</button>
        </div>
        <p class="mt-2 text-xs text-mute">Tekshirish (PowerShell): <code class="font-mono">Get-FileHash BariBiz-Setup.exe</code></p>
      </div>
      <p v-else-if="manifestState === 'none'" class="mt-4 text-sm text-mute" data-test="sha-missing">
        Nazorat yig‘indisi hozir ko‘rsatilmayapti<template v-if="hasContact">. Savollar bo‘lsa:
          <a v-if="CONTACT.phone" :href="'tel:' + CONTACT.phone" class="num font-bold text-brand-ink underline">{{ CONTACT.phone }}</a>
          <template v-if="CONTACT.phone && CONTACT.telegram"> · </template>
          <a v-if="CONTACT.telegram" :href="'https://t.me/' + CONTACT.telegram.replace(/^@/, '')" class="font-bold text-brand-ink underline" rel="noopener">Telegram {{ CONTACT.telegram }}</a>
        </template>.
      </p>
    </div>

    <div class="mt-6 rounded-2xl border border-line bg-card p-5 sm:p-6" data-test="smartscreen">
      <h2 class="text-lg font-extrabold">Windows ogohlantirsa</h2>
      <p class="mt-2 leading-relaxed text-mute">
        Dastur hali raqamli imzo (sertifikat) bilan imzolanmagan, shuning uchun Windows “Windows protected your PC”
        (SmartScreen) oynasini ko‘rsatishi mumkin. <strong class="text-ink">“Подробнее / More info”</strong> ni bosing, so‘ng
        <strong class="text-ink">“Baribir ishga tushirish” (“Run anyway”)</strong> tugmasini bosing.
        Faylni faqat shu sahifadan yuklab oling.
      </p>
    </div>

    <h2 class="mt-10 text-2xl font-extrabold tracking-tight">O‘rnatish tartibi</h2>
    <ol class="mt-4 space-y-3" data-test="steps">
      <li v-for="(s, i) in steps" :key="s.title" class="flex gap-3 rounded-xl border border-line bg-card p-4">
        <span class="num grid h-8 w-8 shrink-0 place-items-center rounded-full bg-brand-soft font-extrabold text-brand-ink" aria-hidden="true">{{ i + 1 }}</span>
        <div class="min-w-0">
          <p class="font-bold">{{ s.title }}</p>
          <p class="mt-1 text-sm leading-relaxed text-mute">{{ s.text }}</p>
        </div>
      </li>
    </ol>
    <p class="mt-4 text-sm text-mute">Hali hisobingiz yo‘qmi? <RouterLink to="/royxat" class="font-bold text-brand-ink underline">Bepul ro‘yxatdan o‘ting</RouterLink> — QR-kodni skanerlaganda ham ochish mumkin.</p>

    <h2 class="mt-10 text-2xl font-extrabold tracking-tight">Tizim talablari</h2>
    <ul class="mt-4 grid gap-3 sm:grid-cols-2" data-test="requirements">
      <li class="rounded-xl border border-line bg-card p-4"><p class="font-bold">Windows 10 yoki 11</p><p class="mt-1 text-sm text-mute">64-bit</p></li>
      <li class="rounded-xl border border-line bg-card p-4"><p class="font-bold">Ekran 1024×768 yoki kattaroq</p><p class="mt-1 text-sm text-mute">Sensorli monoblok ham bo‘ladi</p></li>
      <li class="rounded-xl border border-line bg-card p-4"><p class="font-bold">Internet</p><p class="mt-1 text-sm text-mute">Faqat ulash va sinxronlash uchun; savdo internetsiz ishlaydi</p></li>
      <li class="rounded-xl border border-line bg-card p-4"><p class="font-bold">Ixtiyoriy uskunalar</p><p class="mt-1 text-sm text-mute">Shtrix-kod skaneri, chek printeri (Xprinter)</p></li>
    </ul>
    <p class="mt-6 text-sm text-mute">Yangi versiyalar kassaga o‘zi o‘rnatiladi. Dasturni o‘chirganda savdo ma’lumotlari saqlanib qoladi.</p>
  </section>
</template>
