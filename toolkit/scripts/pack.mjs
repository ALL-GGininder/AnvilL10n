// 建置 release 版，把可以直接執行的檔案放到 toolkit/dist/AnvilKit/。
//
// - GNU 工具鏈建出來的 anvilkit.exe 需要旁邊的 WebView2Loader.dll，連 mcp 模式也一樣，
//   所以兩個檔案一定要一起散布。
// - Rust 會把原始碼的完整路徑寫進執行檔，裡面有這台電腦的使用者名稱。建置時換成短名稱，
//   最後再檢查一次；要散布的檔案一律由這裡產生。
import { execFileSync, execSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const fail = (reason) => {
  console.error(reason);
  process.exit(1);
};

const metadata = JSON.parse(
  execFileSync("cargo", ["metadata", "--format-version=1", "--no-deps"], { cwd: root, maxBuffer: 1 << 26 }),
);
const remap = {
  [process.env.CARGO_HOME ?? join(homedir(), ".cargo")]: "cargo",
  [metadata.target_directory]: "target",
  [root]: "toolkit",
};
const flags = Object.entries(remap).map(([from, to]) => `--remap-path-prefix=${from}=${to}`);
execSync("npm run build", {
  cwd: root,
  stdio: "inherit",
  // 路徑可能有空白，所以不用 RUSTFLAGS，改用以 \x1f 分隔的這一個。
  env: { ...process.env, CARGO_ENCODED_RUSTFLAGS: flags.join("\x1f") },
});

const release = join(metadata.target_directory, "release");
const output = join(root, "dist", "AnvilKit");
const files = ["anvilkit.exe", "WebView2Loader.dll"];

for (const name of files) {
  const path = join(release, name);
  if (!existsSync(path)) fail(`${release} 裡沒有 ${name}，不能打包。請看上面的建置訊息。`);
  const user = basename(homedir());
  const bytes = readFileSync(path);
  for (const encoding of ["utf8", "utf16le"]) {
    if (bytes.includes(Buffer.from(user, encoding))) fail(`${name} 裡有這台電腦的使用者名稱，不能散布。請檢查 pack.mjs 的 remap。`);
  }
}

rmSync(output, { recursive: true, force: true });
mkdirSync(output, { recursive: true });
for (const name of files) {
  copyFileSync(join(release, name), join(output, name));
  console.log(`${name}  ${statSync(join(output, name)).size.toLocaleString("en-US")} 位元組`);
}
// 內建字型包在 anvilkit.exe 裡，授權條款要求一起附上。
mkdirSync(join(output, "licenses"));
copyFileSync(join(root, "crates/theme/font/OFL.txt"), join(output, "licenses", "Unifont-OFL.txt"));
console.log(`已放到 ${output}`);
