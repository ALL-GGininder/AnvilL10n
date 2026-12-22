import { createReadStream, existsSync } from "node:fs";
import { join, normalize } from "node:path";
import type { Plugin } from "vite";
import { defineConfig } from "vitest/config";

/** 樣式表裡的「20g」＝20 個 GUI 像素（計畫 3.5）。 */
export const guiPixels = (): Plugin => ({
  name: "gui-pixels",
  enforce: "pre",
  transform(code, id) {
    if (!/\/src\/.*\.css$/.test(id.replaceAll("\\", "/").split("?")[0])) return;
    return { code: code.replace(/(?<![\w#.-])(-?\d+(?:\.\d+)?)g\b/g, "calc($1*var(--g))"), map: null };
  },
});

/**
 * 只給元件總表（`npm run gallery`）和像素測試：在一般瀏覽器裡沒有 `mcasset` 協定，
 * 改由開發伺服器提供 crates/theme 事先寫好的檔案。發佈版不會用到。
 */
const themes = (folder = process.env.ANVILKIT_THEMES): Plugin => ({
  name: "themes",
  apply: "serve",
  configureServer(server) {
    server.middlewares.use("/theme", (request, response, next) => {
      const path = normalize(decodeURIComponent((request.url ?? "").split("?")[0]));
      if (!folder || path.includes("..") || !existsSync(join(folder, path))) return next();
      response.setHeader("Content-Type", path.endsWith(".json") ? "application/json" : path.endsWith(".css") ? "text/css" : "application/octet-stream");
      createReadStream(join(folder, path)).pipe(response);
    });
  },
});

export default defineConfig({
  clearScreen: false,
  plugins: [guiPixels(), themes()],
  server: { port: 1420, strictPort: true },
  build: {
    // Windows 11 內建的 WebView2 會自動更新，不必轉成舊語法。
    target: "chrome130",
    // 內嵌成 data: 會被算進腳本大小，也不方便核對圖片來源。
    assetsInlineLimit: 0,
  },
  test: { environment: "happy-dom", include: ["tests/**/*.test.ts"] },
});
