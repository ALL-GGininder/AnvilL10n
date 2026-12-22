// 在主程式真正的視窗裡測：`npm run test:app`，會打開視窗。要先執行 `npm run pack`。
import { defineConfig } from "vitest/config";

export default defineConfig({
  root: import.meta.dirname,
  test: { environment: "node", include: ["tests-pixel/app.test.ts"], testTimeout: 180_000, hookTimeout: 300_000 },
});
