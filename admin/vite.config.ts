import { defineConfig } from 'vitest/config'
import vue from '@vitejs/plugin-vue'

// Vendor admin panel. Built for the /admin/ base path: served by nginx at admin.baribiz.uz/admin/ or by the Go
// server itself with ADMIN_STATIC_DIR (see docs/ops/README.md). The API is always same-origin (/api/v1/admin).
export default defineConfig({
  base: '/admin/',
  plugins: [vue()],
  server: { port: 5174, proxy: { '/api': 'http://localhost:8080' } },
  build: { outDir: 'dist', sourcemap: false },
  test: { environment: 'jsdom', include: ['src/**/*.test.ts'] },
})
