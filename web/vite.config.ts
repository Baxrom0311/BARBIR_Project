import { defineConfig } from 'vitest/config'
import vue from '@vitejs/plugin-vue'
import { isPublishable } from './src/legal/gate'

export default defineConfig({
  plugins: [vue()],
  server: { fs: { allow: ['..'] }, proxy: { '/api': 'http://localhost:8080' } },
  test: { environment: 'jsdom', include: ['src/**/*.test.ts'] },
  ssgOptions: {
    script: 'async',
    formatting: 'minify',
    dirStyle: 'nested',
    // /shartlar and /maxfiylik are always prerendered (calm notice + noindex while not ready),
    // but listed in sitemap.xml only when the documents are publishable.
    async onFinished() {
      // @ts-expect-error node types are not installed in this project
      const { writeFileSync } = await import('node:fs')
      const urls = ['', 'yuklab-olish', ...(isPublishable() ? ['shartlar', 'maxfiylik'] : [])]
      const xml = `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${urls.map((u) => `  <url><loc>https://baribiz.uz/${u}</loc></url>`).join('\n')}\n</urlset>\n`
      writeFileSync('dist/sitemap.xml', xml)
    },
  },
})
