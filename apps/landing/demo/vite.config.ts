import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig, type Plugin } from "vite";

// The demo only has Latin text, and every browser that runs it takes woff2.
const unusedFonts = /\.woff$|cyrillic|greek|vietnamese|Calibre-(Thin|Light|Black)/;
const dropUnusedFonts: Plugin = {
  name: "drop-unused-fonts",
  generateBundle(_, bundle) {
    for (const file of Object.keys(bundle)) if (unusedFonts.test(file)) delete bundle[file];
  },
};

// Bolty's own UI over invented mail. Astro serves the result at /demo/, where the page frames it.
export default defineConfig({
  root: import.meta.dirname,
  base: "./",
  plugins: [svelte(), tailwindcss(), dropUnusedFonts],
  build: {
    outDir: "../public/demo",
    emptyOutDir: true,
    chunkSizeWarningLimit: 1500,
    // Email frames ask for Calibre by its plain name (UiPlatform.fontBaseUrl).
    rollupOptions: { output: { assetFileNames: "assets/[name][extname]" } },
  },
});
