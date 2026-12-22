import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [react(), tailwindcss()],
  // The page's security policy admits files of its own origin only, so nothing is inlined.
  build: { assetsInlineLimit: 0 },
  // `npm run dev` against a server on the documented address. The proxy makes it one origin.
  server: {
    proxy: { '/api': { target: 'http://127.0.0.1:8444', headers: { origin: 'http://127.0.0.1:8444' }, changeOrigin: true } },
  },
});
