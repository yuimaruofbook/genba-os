import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

// 開発時は /api を Rust バックエンド (127.0.0.1:8080) にプロキシする
export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: {
      '/api': 'http://127.0.0.1:8080',
    },
  },
  build: {
    outDir: 'dist',
    sourcemap: false,
  },
})
