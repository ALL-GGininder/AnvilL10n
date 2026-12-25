// 建置 release 版，把可以直接執行的檔案放到 toolkit/dist/AnvilKit/。
//
// - GNU 工具鏈建出來的 anvilkit.exe 需要旁邊的 WebView2Loader.dll，連 mcp 模式也一樣，
//   所以兩個檔案一定要一起散布。
// - Rust 會把原始碼的完整路徑寫進執行檔，裡面有這台電腦的使用者名稱。建置時換成短名稱，
//   最後再檢查一次；要散布的檔案一律由這裡產生。
import { execFileSync, execSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { checkLock } from "./check-lock.mjs";
import { writeLicenses } from "./licenses.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const fail = (reason) => {
  console.error(reason);
  process.exit(1);
};

// 先核對：lock 填錯的主程式裝不了元件，不值得花時間建置。
let component;
try {
  component = checkLock();
} catch (error) {
  fail(error.message);
}

// 給使用者看的說明，一起放進資料夾。
const guide = readFileSync(join(root, "讀我.txt"), "utf8");
const { version } = JSON.parse(readFileSync(join(root, "package.json"), "utf8"));
if (!guide.startsWith(`AnvilKit ${version}\n`)) fail(`讀我.txt 的第一行不是「AnvilKit ${version}」。請更新裡面的版本與網址。`);

// 直接上傳到 Google 用的用戶端代碼，從 Google 下載的 JSON，不進版控。沒有時照樣能建置，只是沒有這個選項。
const clientFile = join(root, "google-client.json");
const client = existsSync(clientFile) ? JSON.parse(readFileSync(clientFile, "utf8")).installed : { client_id: "", client_secret: "" };
if (!client) fail("google-client.json 不是「電腦版應用程式」的用戶端。請在 Google 建立這一種，再下載一次。");
if (client.client_id && !/^[\w.-]+\.apps\.googleusercontent\.com$/.test(client.client_id)) fail("google-client.json 裡的 client_id 不對，請重新下載。");
if (!client.client_id && process.argv.includes("--google")) fail("沒有 toolkit/google-client.json，做出來的版本不能直接上傳到 Google。說明見 docs/開發.md 的「Google 專案」。");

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
  env: { ...process.env, CARGO_ENCODED_RUSTFLAGS: flags.join("\x1f"), ANVILKIT_GOOGLE_ID: client.client_id, ANVILKIT_GOOGLE_SECRET: client.client_secret },
});

const release = join(metadata.target_directory, "release");
const output = join(root, "dist", "AnvilKit");
const files = ["anvilkit.exe", "WebView2Loader.dll"];

const user = basename(homedir());
for (const name of files) {
  const path = join(release, name);
  if (!existsSync(path)) fail(`${release} 裡沒有 ${name}，不能打包。請看上面的建置訊息。`);
  const bytes = readFileSync(path);
  // 只有開發版可以改用另一份 component.lock.json、假的 Java 和假的官方網站。
  const left = ["LOCK", "JAVA", "MOJANG", "FABRIC", "PAPER", "GOOGLE", "BACKUPS", "SERVER_PATIENCE", "SERVER_RESTART", "SERVER_POWER"].map((what) => `ANVILKIT_${what}`).filter((what) => bytes.includes(what));
  if (left.length) fail(`${name} 還留著測試用的 ${left.join("、")}，不能散布。請確認建置的是 release 版。`);
  if (name === "anvilkit.exe" && !bytes.includes(component.sha256)) fail(`${name} 裡沒有元件的 SHA-256，不是用目前的 component.lock.json 建置的。`);
  if (name === "anvilkit.exe" && client.client_id && !bytes.includes(client.client_id)) fail(`${name} 裡沒有 google-client.json 的用戶端代碼，請再執行一次。`);
  for (const encoding of ["utf8", "utf16le"]) {
    if (bytes.includes(Buffer.from(user, encoding))) fail(`${name} 裡有這台電腦的使用者名稱，不能散布。請檢查 pack.mjs 的 remap。`);
  }
}

rmSync(output, { recursive: true, force: true });
mkdirSync(output, { recursive: true });
for (const name of files) {
  copyFileSync(join(release, name), join(output, name));
  const sha256 = createHash("sha256").update(readFileSync(join(output, name))).digest("hex");
  console.log(`${name}  ${statSync(join(output, name)).size.toLocaleString("en-US")} 位元組  SHA-256 ${sha256}`);
}
// 套件、執行階段和字型都包在 anvilkit.exe 裡，授權條款要求一起附上。
try {
  console.log(`licenses：${writeLicenses(join(output, "licenses"))} 個套件`);
} catch (error) {
  rmSync(output, { recursive: true, force: true });
  fail(error.message);
}
// 加上 BOM 和 Windows 的換行，舊的記事本也讀得懂。
writeFileSync(join(output, "讀我.txt"), `\ufeff${guide.replaceAll("\n", "\r\n")}`);
console.log(`直接上傳到 Google：${client.client_id ? "有" : "沒有（缺 google-client.json）"}`);
console.log(`已放到 ${output}`);
