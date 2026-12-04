import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import path from 'node:path'

export default defineConfig({
  plugins: [react()],
  resolve: { alias: { '@': path.resolve(__dirname, './src') } },
  server: { port: 3017, host: true },
  // No source maps: the output is served behind Cloudflare Access, but there is no reason to ship them.
  build: { outDir: 'dist', sourcemap: false },
})
