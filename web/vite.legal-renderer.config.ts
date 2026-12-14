import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

export default defineConfig({
  plugins: [react()],
  ssr: { noExternal: true },
  build: {
    ssr: 'tools/legal-pdf-renderer.tsx',
    outDir: 'legal-renderer-dist',
    rollupOptions: { output: { entryFileNames: 'pdf-renderer.js' } },
  },
})
