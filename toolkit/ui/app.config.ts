// 在主程式真正的視窗裡測：`npm run test:app`，會打開視窗。`app` 和 `real` 要先執行 `npm run pack`；只測其中一個用 `npm run test:app -- map`、`-- mods`、`-- real` `-- items` 或 `-- entities`（村民商人與生怪磚）。
import { defineConfig } from "vitest/config";

export default defineConfig({
  root: import.meta.dirname,
  test: { environment: "node", include: ["tests-pixel/app.test.ts", "tests-pixel/map.test.ts", "tests-pixel/mods.test.ts", "tests-pixel/real.test.ts", "tests-pixel/items.test.ts", "tests-pixel/entities.test.ts"], fileParallelism: false, testTimeout: 180_000, hookTimeout: 300_000 },
});
