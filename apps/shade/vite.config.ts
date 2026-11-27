import { defineConfig } from "vite";

// Tauri expects a fixed port; see src-tauri/tauri.conf.json build.devUrl.
export default defineConfig({
  clearScreen: false,
  server: { port: 1430, strictPort: true },
  build: { target: "es2022", outDir: "dist", emptyOutDir: true },
});
