// 在主程式真正的視窗裡測：`npm run test:app`，會打開視窗。`app` 要先執行 `npm run pack`；只測一個工具用 `npm run test:app -- map` 或 `-- items`。
import { defineConfig } from "vitest/config";

export default defineConfig({
  root: import.meta.dirname,
  test: { environment: "node", include: ["tests-pixel/app.test.ts", "tests-pixel/map.test.ts", "tests-pixel/items.test.ts"], fileParallelism: false, testTimeout: 180_000, hookTimeout: 300_000 },
});
