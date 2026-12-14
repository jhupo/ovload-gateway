import type { KnipConfig } from 'knip'

const config: KnipConfig = {
  entry: ['tools/legal-pdf-renderer.tsx', 'vite.legal-renderer.config.ts'],
  ignore: ['src/tanstack-table.d.ts'],
}

export default config
