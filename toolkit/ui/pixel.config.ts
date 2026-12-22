// 需要 Edge 的測試，和一般測試分開：`npm run test:pixels`，約兩分鐘。
import { defineConfig } from "vitest/config";

export default defineConfig({
  root: import.meta.dirname,
  test: {
    environment: "node",
    include: ["tests-pixel/pixel.test.ts", "tests-pixel/use.test.ts"],
    globalSetup: "tests-pixel/setup.ts",
    testTimeout: 60_000,
    hookTimeout: 60_000,
  },
});
