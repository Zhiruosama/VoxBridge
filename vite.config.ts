import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  envPrefix: ['VITE_'],
  build: {
    target: 'es2022',
    // Avoid a separate WebView request for every icon shared across window entries.
    rollupOptions: { output: { manualChunks: { icons: ['lucide-react'] } } },
  },
});
