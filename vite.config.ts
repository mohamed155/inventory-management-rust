import { readFileSync } from 'node:fs';
import path from 'node:path';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

const { version } = JSON.parse(readFileSync('./package.json', 'utf8')) as {
  version: string;
};

export default defineConfig({
  base: './',
  // The app version is sent with error reports (spec 007, FR-021).
  define: { __APP_VERSION__: JSON.stringify(version) },
  // Spec 009 research R16: `TAURI_ENV_PLATFORM` tells the frontend which platform it was built for.
  envPrefix: ['VITE_', 'TAURI_ENV_'],
  plugins: [react(), tailwindcss()],
  // Vite looks for every `*.html` file in the repository to find dependencies. The Rust, Gradle and
  // NDK build output under `target/` and `src-tauri/gen/*/build` holds thousands of them, which made
  // every dev start wait about 14 s. The app has one entry page.
  optimizeDeps: { entries: ['index.html'] },
  server: {
    watch: { ignored: ['**/target/**', '**/src-tauri/**', '**/.agents/**', '**/specs/**'] },
  },
  resolve: {
    alias: {
      '@': path.resolve(__dirname, './src'),
    },
  },
});
