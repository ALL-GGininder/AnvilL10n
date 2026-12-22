import { defineConfig } from "vitest/config";

export default defineConfig({
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: {
    // Windows 11 內建的 WebView2 會自動更新，不必轉成舊語法。
    target: "chrome120",
    // 內嵌成 data: 會被算進腳本大小，也不方便核對圖片來源。
    assetsInlineLimit: 0,
  },
  test: { environment: "happy-dom", include: ["tests/**/*.test.ts"] },
});
