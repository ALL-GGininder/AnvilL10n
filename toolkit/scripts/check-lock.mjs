// 核對 component.lock.json 和 repo 的 dist/ 裡要發佈的元件 zip：`npm run check:lock`。
//
// 主程式只接受大小和 SHA-256 都相同的 zip，填錯的話，發佈之後誰都裝不起來。`npm run pack` 會先做這一步。
// 元件單獨發佈，tag 是 component-v<元件版本>；v<版本> 是主程式的。
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const RELEASES = "https://github.com/ALL-GGininder/AnvilL10n/releases/download";

/** 回傳 zip 的位置；有任何一項不符就丟出全部的原因。 */
export function checkLock(lockFile = join(root, "component.lock.json"), folder = join(root, "../dist")) {
  const lock = JSON.parse(readFileSync(lockFile, "utf8"));
  const file = `${lock.name}-component-${lock.version}.zip`;
  const zip = join(folder, file);
  if (!existsSync(zip)) {
    throw new Error(`找不到 ${zip}，不能核對。請先在 repo 執行 tools/package.py --release；已經發佈的版本，把元件發佈頁的 zip 放到這裡。`);
  }
  const bytes = readFileSync(zip);
  // 用 Windows 內建的 tar 讀 zip 裡的 component.json。
  const manifest = JSON.parse(execFileSync(join(process.env.SystemRoot, "System32/tar.exe"), ["-xOf", zip, "component.json"], { encoding: "utf8" }));
  const expected = {
    name: manifest.name, version: manifest.version, protocol: manifest.protocol,
    url: `${RELEASES}/component-v${lock.version}/${file}`, sha256: createHash("sha256").update(bytes).digest("hex"), size: bytes.length,
  };
  const wrong = Object.entries(expected).filter(([key, value]) => lock[key] !== value)
    .map(([key, value]) => `  ${key}：寫的是 ${JSON.stringify(lock[key])}，應該是 ${JSON.stringify(value)}`);
  if (wrong.length > 0) throw new Error(`component.lock.json 和 ${file} 不符，發佈後會裝不起來：\n${wrong.join("\n")}`);
  return { zip, ...expected };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const { zip, sha256, size } = checkLock();
    console.log(`component.lock.json 和元件相同：${zip}\n${size.toLocaleString("en-US")} 位元組，SHA-256 ${sha256}`);
  } catch (error) {
    console.error(error.message);
    process.exit(1);
  }
}
