// 產生 dist/AnvilKit/licenses：AnvilKit 自己的，以及連結進 anvilkit.exe 的每個套件、執行階段和字型的授權全文。
//
// 套件清單直接問 cargo，所以改了相依也不會漏。授權文字取自套件自己的檔案；套件沒有附時，
// 用 toolkit/licenses/ 裡從原專案取得的那一份。兩邊都沒有就停止，不能散布。
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const TARGET = "x86_64-pc-windows-gnu";
const IS_LICENSE = /^(licen[cs]e|copying|copyright|notice|unlicense)/i;
/** 套件沒有附授權檔時用哪一份。 */
const FALLBACK = {
  "alloc-stdlib": "alloc-stdlib.txt", "webview2-com": "webview2-com.txt", "webview2-com-sys": "webview2-com.txt",
  "winapi-x86_64-pc-windows-gnu": "winapi.txt",
};

const read = (path) => readFileSync(path, "utf8").replaceAll("\r\n", "\n").trim();

/** @param {string} folder @returns {string[]} */
export function licenseTexts(folder) {
  return readdirSync(folder)
    .filter((name) => IS_LICENSE.test(name) && statSync(join(folder, name)).isFile())
    .sort()
    .map((name) => read(join(folder, name)))
    .filter(Boolean);
}

/** 每個套件一行，後面是不重複的授權全文。少了哪一個就丟出錯誤。 */
export function render(packages) {
  const missing = packages.filter((p) => !p.license || p.texts.length === 0).map((p) => `${p.name} ${p.version}`);
  if (missing.length > 0) {
    throw new Error(`這些套件沒有授權文字，不能散布：${missing.join("、")}。請把原專案的授權放進 toolkit/licenses/，並加到 licenses.mjs 的 FALLBACK。`);
  }
  const texts = new Map();
  for (const { texts: own } of packages) for (const text of own) if (!texts.has(text)) texts.set(text, texts.size + 1);
  const list = packages.map((p) => `${p.name} ${p.version}\n  授權：${p.license}\n  原始碼：${p.source}\n  全文：${p.texts.map((t) => `[${texts.get(t)}]`).join(" ")}`);
  const line = "=".repeat(78);
  return [
    "AnvilKit 使用的第三方套件", "",
    `共 ${packages.length} 個。每一項的「全文」是後面授權文字的編號。`,
    "MPL-2.0 的套件沒有修改過，原始碼可以從列出的網址取得。", "",
    ...list,
    ...[...texts].map(([text, at]) => `\n${line}\n[${at}]\n${line}\n\n${text}`), "",
  ].join("\n");
}

/** 連結進執行檔的套件，不含建置工具和程序巨集。 */
export function linked() {
  const cargo = (...args) => execFileSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 27 });
  const metadata = JSON.parse(cargo("metadata", "--locked", "--format-version=1", "--filter-platform", TARGET));
  const all = new Map(metadata.packages.map((p) => [`${p.name} v${p.version}`, p]));
  const tree = cargo("tree", "--locked", "-p", "anvilkit", "-e", "normal,no-proc-macro", "--target", TARGET, "--prefix", "none", "-f", "{p}");
  const names = new Set(tree.split("\n").filter(Boolean).map((line) => line.split(" ").slice(0, 2).join(" ")));
  const crates = [...names].sort().map((name) => all.get(name)).filter((p) => p.source !== null).map((p) => {
    const own = licenseTexts(dirname(p.manifest_path));
    const spare = FALLBACK[p.name];
    return {
      name: p.name, version: p.version, license: p.license,
      source: `https://crates.io/crates/${p.name}/${p.version}`,
      texts: own.length === 0 && spare ? [read(join(root, "licenses", spare))] : own,
    };
  });
  return [...crates, ...bundled()];
}

/** 打包進介面的 npm 套件。只有直接使用的：它們都沒有再用別的套件，有的話就停下來。 */
export function bundled() {
  const { dependencies } = JSON.parse(readFileSync(join(root, "package.json"), "utf8"));
  return Object.keys(dependencies).sort().map((name) => {
    const folder = join(root, "node_modules", name);
    const { version, license, dependencies: more = {} } = JSON.parse(readFileSync(join(folder, "package.json"), "utf8"));
    if (Object.keys(more).length > 0) throw new Error(`${name} 還用了別的套件：${Object.keys(more).join("、")}。請把它們也列進 licenses.mjs。`);
    return { name, version, license, source: `https://www.npmjs.com/package/${name}/v/${version}`, texts: licenseTexts(folder) };
  });
}

/** 寫進 `folder`，回傳套件數。 */
export function writeLicenses(folder) {
  const packages = linked();
  const text = render(packages);
  mkdirSync(folder, { recursive: true });
  writeFileSync(join(folder, "Packages.txt"), text);
  // 標準函式庫的授權由工具鏈附上。
  const sysroot = execFileSync("rustc", ["--print", "sysroot"], { cwd: root, encoding: "utf8" }).trim();
  const std = join(sysroot, "share/doc/rust/COPYRIGHT-library.html");
  if (!existsSync(std)) throw new Error(`找不到 Rust 標準函式庫的授權：${std}。請用 rustup 安裝完整的工具鏈（rust-docs 以外的部分）。`);
  copyFileSync(std, join(folder, "Rust-std.html"));
  copyFileSync(join(root, "../LICENSE"), join(folder, "AnvilKit.txt"));
  copyFileSync(join(root, "crates/theme/font/OFL.txt"), join(folder, "Unifont-OFL.txt"));
  for (const name of ["MinGW-w64.txt", "WebView2Loader.txt"]) copyFileSync(join(root, "licenses", name), join(folder, name));
  return packages.length;
}
