import { svelte } from '@sveltejs/vite-plugin-svelte'
import { defineConfig } from 'vite'

export default defineConfig({
  root: 'ui',
  plugins: [svelte()],
  clearScreen: false,
  // Tauri expects this exact port.
  server: { port: 1420, strictPort: true },
  // The app runs only in WebView2, which is always up to date.
  build: { target: 'chrome120' },
})
