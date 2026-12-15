import { defineConfig } from 'vite';

export default defineConfig({
  base: './',
  root: new URL('.', import.meta.url).pathname,
  build: {
    outDir: new URL('./dist', import.meta.url).pathname,
    emptyOutDir: true,
    target: 'es2022',
  },
  worker: { format: 'es' },
});
