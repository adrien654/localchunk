import { defineConfig } from 'vite';

// Interface de LocalChunk Client : même feuille de style (style Minecraft) que l'app serveur.
export default defineConfig({
  root: 'src/client-renderer',
  base: './',
  build: {
    outDir: '../../dist/client-renderer',
    emptyOutDir: true,
    sourcemap: false,
    modulePreload: { polyfill: false },
  },
  oxc: { jsx: { runtime: 'automatic' } },
});
