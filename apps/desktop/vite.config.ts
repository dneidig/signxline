import vue from "@vitejs/plugin-vue";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [vue()],
  // Keep the Rust compiler's messages on the screen in `tauri dev`.
  clearScreen: false,
  server: {
    // tauri.conf.json names this port, so another one would show an empty window.
    port: 1420,
    strictPort: true,
    // Cargo's output is large and not part of the page.
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    outDir: "dist",
    // The web view of macOS 12, the oldest one the app supports.
    target: "safari15",
  },
  test: {
    environment: "happy-dom",
    // release/*.test.mjs are run by `node --test`.
    include: ["src/**/*.test.ts"],
  },
});
