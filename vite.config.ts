import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";

const host = process.env.TAURI_DEV_HOST;

// https://v2.tauri.app/start/frontend/vite/
export default defineConfig({
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  envPrefix: ["VITE_", "TAURI_ENV_*"],
  build: {
    // WebView2 (Windows) is Chromium; WKWebView (macOS 26) is modern Safari.
    target: "es2021",
    minify: !process.env.TAURI_ENV_DEBUG,
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
    // pixi.js + the Live2D runtime are one ~650 kB chunk; it is loaded from disk, not the network.
    chunkSizeWarningLimit: 1000,
    // Pages: the widget, the ask palette, the conversation window and the snip overlay.
    rolldownOptions: {
      input: {
        main: fileURLToPath(new URL("./index.html", import.meta.url)),
        palette: fileURLToPath(new URL("./palette.html", import.meta.url)),
        detail: fileURLToPath(new URL("./detail.html", import.meta.url)),
        snip: fileURLToPath(new URL("./snip.html", import.meta.url)),
        translate: fileURLToPath(new URL("./translate.html", import.meta.url)),
      },
    },
  },
});
