// 開啟元件總表：先由 crates/theme 寫出三份材質，再啟動開發伺服器。
//
//     npm run gallery
//
// 材質放在 cargo 的 target 資料夾，不在 repo 裡；`game` 那份含官方材質，不可公開。
import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const cargo = (...args) => execFileSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 26, stdio: ["ignore", "pipe", "inherit"] });

/** 寫出材質，回傳資料夾和實際做出來的種類。沒有安裝遊戲時沒有 `game`。 */
export function dumpThemes(kinds = ["builtin", "fake", "game"]) {
  const target = JSON.parse(cargo("metadata", "--format-version=1", "--no-deps")).target_directory;
  const folder = join(target, "gallery");
  mkdirSync(folder, { recursive: true });
  const made = kinds.filter((kind) => {
    try {
      cargo("run", "-q", "-p", "anvilkit-theme", "--example", "dump", "--", join(folder, kind), kind);
      return true;
    } catch (error) {
      if (kind !== "game") throw error;
      console.warn("沒有可用的遊戲，略過 game。");
      return false;
    }
  });
  return { folder, made };
}

/** 啟動開發伺服器，回傳它和網址。 */
export async function serveGallery(folder, port) {
  process.env.ANVILKIT_THEMES = folder;
  const { createServer } = await import("vite");
  // Windows 的 localhost 有 ::1 和 127.0.0.1 兩個，Vite 只聽其中一個，在 GitHub 上有一次連線被拒絕，推定是 Edge 連到另一個。
  // 測試用的網址由這裡決定，所以指定一個；固定的連接埠是給主程式的，它要用 localhost。
  const host = port === 0 ? "127.0.0.1" : undefined;
  const server = await createServer({ root: join(root, "ui"), configFile: join(root, "ui/vite.config.ts"), logLevel: "warn", server: { host, port, strictPort: port !== 0, hmr: false } });
  await server.listen();
  return { server, url: `${server.resolvedUrls.local[0]}gallery/` };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { folder, made } = dumpThemes();
  const { url } = await serveGallery(folder, 1430);
  for (const kind of made) console.log(`${url}?theme=${kind}`);
}
