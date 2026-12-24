// 在主程式的視窗裡測翻譯時共用的準備：建置、兩種風格的遊戲資料夾、假元件，和模擬的 Agent。
import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { afterAll, beforeAll } from "vitest";
import type { Page } from "./browser";
import { writeFakeGame } from "./fake-game";
import { Screen, sleep } from "./screen";

export const root = resolve(import.meta.dirname, "../..");
export const cargo = (...args: string[]) => execFileSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 26, stdio: ["ignore", "pipe", "inherit"] });

export let exe = "";
/** 測試用的檔案都在這裡；路徑含中文與空白。 */
export let base = "";
/** 目前這種風格的檔案，和主程式要讀的遊戲資料夾。 */
export let files = "";
export let minecraft = "";

/** 同一套測試在兩種風格各跑一次，不靠這台電腦有沒有裝遊戲。 */
export const STYLES = [["builtin", "找不到遊戲"], ["vanilla", "假遊戲"]];
export const useStyle = (theme: string, group: string) => beforeAll(() => {
  files = join(base, `${theme} ${group}`);
  minecraft = join(files, "遊戲");
  Screen.shots = theme;
  mkdirSync(minecraft, { recursive: true });
  if (theme === "vanilla") writeFakeGame(minecraft);
});
export const themeOf = (page: Page) => page.eval("document.documentElement.dataset.theme");

export const pack = (name: string, version: string, ...options: string[]) => {
  const folder = join(files, name);
  cargo("run", "-q", "-p", "fake-component", "--example", "pack", "--", folder, version, ...options);
  return folder;
};

/** 建置主程式與假元件；整個檔案共用。 */
export function useHost(): void {
  beforeAll(() => {
    execFileSync("npm run build:ui", { cwd: root, shell: true, stdio: "ignore" });
    // 介面包進執行檔，和發佈版一樣不靠開發伺服器。
    cargo("build", "-q", "-p", "anvilkit", "--features", "custom-protocol");
    const built = join(JSON.parse(cargo("metadata", "--format-version=1", "--no-deps")).target_directory, "debug");
    base = mkdtempSync(join(tmpdir(), "anvilkit 地圖-"));
    const program = join(base, "程式");
    mkdirSync(program);
    for (const name of ["anvilkit.exe", "WebView2Loader.dll"]) cpSync(join(built, name), join(program, name));
    exe = join(program, "anvilkit.exe");
    // 開發版可以換掉內建的 component.lock.json，才裝得了假元件；`mcp map` 也要讀到同一份。
    process.env.ANVILKIT_LOCK = join(base, "lock.json");
    writeFileSync(process.env.ANVILKIT_LOCK, JSON.stringify({ name: "anvill10n", version: "1.0.0", protocol: 1, url: "", sha256: "", size: 0 }));
  }, 600_000);
  afterAll(async () => {
    for (let left = 20; left > 0; left--, await sleep(250)) {
      try { return rmSync(base, { recursive: true, force: true }); } catch { /* 程序還沒放開檔案 */ }
    }
  });
}

/** 像使用者的 Agent 一樣連到 `anvilkit.exe mcp map` 或 `mcp mods`。 */
export class Agent {
  #id = 0;
  #waiting = new Map<number, (message: any) => void>();
  readonly #child: ChildProcess;

  constructor(home: string, program = exe, kind: "map" | "mods" = "map") {
    this.#child = spawn(program, ["mcp", kind], { stdio: ["pipe", "pipe", "ignore"], env: { ...process.env, ANVILKIT_HOME: home } });
    createInterface({ input: this.#child.stdout! }).on("line", (line) => {
      const message = JSON.parse(line);
      this.#waiting.get(message.id)?.(message);
    });
  }

  request(method: string, params: object): Promise<any> {
    const id = ++this.#id;
    return new Promise((done, fail) => {
      const late = setTimeout(() => fail(new Error(`Agent 等不到回答：${method}`)), 20_000);
      this.#waiting.set(id, ({ result, error }) => { clearTimeout(late); if (error) fail(new Error(error.message)); else done(result); });
      this.#child.stdin!.write(`${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`);
    });
  }

  async start(): Promise<this> {
    await this.request("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "test-agent", version: "1" } });
    this.#child.stdin!.write(`${JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" })}\n`);
    return this;
  }

  /** 成功時是結果，工具拒絕時是 `{ error }`。 */
  async call(name: string, args: object = {}): Promise<any> {
    const { isError, structuredContent, content } = await this.request("tools/call", { name, arguments: args });
    return isError ? { error: content[0].text } : structuredContent;
  }

  async stop(): Promise<void> {
    const ended = new Promise((done) => this.#child.once("exit", done));
    this.#child.stdin!.end();
    await ended;
  }
}
