// 在主程式的視窗裡管理伺服器：`npm run test:app -- servers`。
//
// Mojang 由本機的假網站扮演，Java 由假伺服器扮演，所以不需要網路，也沒有真的同意任何 EULA。
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, mkdirSync, cpSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { type Server, createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, test } from "vitest";
import { type Browser, openApp } from "./browser";
import { writeFakeGame, zip } from "./fake-game";
import { STYLES, cargo, root } from "./host";
import { Screen, alive, sleep } from "./screen";

const sha1 = (bytes: Buffer) => createHash("sha1").update(bytes).digest("hex");
const LANG = { "commands.stop.stopping": "要關門了", "multiplayer.player.joined": "歡迎 %s 光臨", "multiplayer.player.left": "%s 回家了" };

let base = "";
let exe = "";
let site: Server;
const env: Record<string, string> = {};
/** 假網站被要過哪些檔案。 */
const asked: string[] = [];

beforeAll(async () => {
  execFileSync("npm run build:ui", { cwd: root, shell: true, stdio: "ignore" });
  cargo("build", "-q", "-p", "anvilkit", "--features", "custom-protocol,servers");
  cargo("build", "-q", "-p", "anvilkit-server", "--bin", "fake-server");
  const built = join(JSON.parse(cargo("metadata", "--format-version=1", "--no-deps")).target_directory, "debug");
  base = mkdtempSync(join(tmpdir(), "anvilkit 伺服器-"));
  mkdirSync(join(base, "程式"));
  for (const name of ["anvilkit.exe", "WebView2Loader.dll"]) cpSync(join(built, name), join(base, "程式", name));
  exe = join(base, "程式", "anvilkit.exe");

  const files = new Map<string, Buffer>();
  site = createServer((request, response) => {
    asked.push(request.url!);
    const body = files.get(request.url!);
    response.writeHead(body ? 200 : 404, { "Content-Length": body?.length ?? 0 }).end(body);
  });
  await new Promise<void>((done) => site.listen(0, "127.0.0.1", done));
  const url = `http://127.0.0.1:${(site.address() as AddressInfo).port}`;
  const versions = ["26.4.1", "1.21.11"].map((id) => {
    const jar = zip({
      "version.json": Buffer.from(JSON.stringify({ id, world_version: 5141, java_component: "java-runtime-epsilon", java_version: 25 })),
      "assets/minecraft/lang/en_us.json": Buffer.from(JSON.stringify(LANG)),
    });
    files.set(`/${id}.jar`, jar);
    const info = Buffer.from(JSON.stringify({
      downloads: { server: { url: `${url}/${id}.jar`, sha1: sha1(jar), size: jar.length } }, javaVersion: { component: "java-runtime-epsilon", majorVersion: 25 },
    }));
    files.set(`/${id}.json`, info);
    return { id, type: "release", url: `${url}/${id}.json`, sha1: sha1(info) };
  });
  files.set("/version_manifest_v2.json", Buffer.from(JSON.stringify({ versions })));
  Object.assign(env, { ANVILKIT_MOJANG: url, ANVILKIT_JAVA: join(built, "fake-server.exe") });
}, 600_000);

afterAll(async () => {
  site?.close();
  for (let left = 20; left > 0; left--, await sleep(250)) {
    try { return rmSync(base, { recursive: true, force: true }); } catch { /* 程序還沒放開檔案 */ }
  }
});

/** 正在執行的假 Java。 */
const running = (home: string): number[] => {
  const servers = join(home, "servers");
  if (!existsSync(servers)) return [];
  return readdirSync(servers).map((id) => join(servers, id, "run.json")).filter((file) => existsSync(file)).map((file) => JSON.parse(readFileSync(file, "utf8")).java.id as number).filter(alive);
};
const until = async (what: string, done: () => boolean) => {
  for (let left = 200; !done(); left--, await sleep(50)) if (left === 0) throw new Error(`等不到：${what}`);
};

describe.each(STYLES)("從建立到停止，%s 風格（%s）", (theme) => {
  let home = "";
  let app: Browser;
  let screen: Screen;
  const start = async () => {
    app = await openApp(exe, { ...env, ANVILKIT_MINECRAFT: join(base, theme, "遊戲") }, home);
    screen = await Screen.open(app, "servers");
  };

  beforeAll(async () => {
    home = join(base, theme, "home");
    const game = join(base, theme, "遊戲");
    mkdirSync(game, { recursive: true });
    if (theme === "vanilla") writeFakeGame(game);
    Screen.shots = `servers-${theme}`;
    asked.length = 0;
    await start();
  });
  afterAll(async () => {
    for (const id of running(home)) process.kill(id);
    await app?.stop();
  });

  test("打開分頁時不連線，也不建立資料夾", async () => {
    await screen.shows("建立伺服器");
    await screen.shot("empty");
    expect(asked).toEqual([]);
    expect(existsSync(join(home, "servers"))).toBe(false);
  });

  test("用滑鼠從建立走到可以加入", async () => {
    await screen.click("建立伺服器");
    await screen.shows("遊戲版本");
    await screen.shot("create");
    await screen.click("建立");
    await screen.shows("使用前要先同意 Minecraft 的 EULA");
    await screen.shot("eula");
    const files = join(home, "servers", readdirSync(join(home, "servers"))[0], "files");
    expect(readFileSync(join(files, "eula.txt"), "utf8")).toContain("eula=false");
    await screen.click("啟動");
    await screen.shows("還不能啟動");
    expect(running(home)).toEqual([]);
    await screen.click("我已閱讀並同意");
    await screen.shows("準備好了，可以啟動。");
    expect(readFileSync(join(files, "eula.txt"), "utf8")).toBe("#自編的說明\neula=true\n");
    await screen.click("啟動");
    await screen.shows("可以加入了，已經執行");
    await screen.shot("running");
    expect(running(home)).toHaveLength(1);
  });

  test("主控台可以送指令，輸出很多時畫面還能操作", async () => {
    await screen.click("主控台");
    const type = async (text: string) => {
      await app.page.eval(`document.querySelector("#panel-servers input[placeholder^=輸入指令]").focus()`);
      await app.page.type(text);
      await app.page.key("Enter");
    };
    await type("say 大家好 😀");
    await screen.shows("收到：say 大家好 😀");
    await screen.shot("console");
    await type("fake flood 100000");
    await type("say 還活著");
    const took = await screen.shows("收到：say 還活著", 30_000);
    expect(took).toBeLessThan(15_000);
    // 只留最後的，畫面才不會越來越慢。
    expect(await app.page.eval<number>(`document.querySelector(".kit-log").childElementCount`)).toBeLessThanOrEqual(2000);
    await screen.click("總覽");
    await screen.shows("可以加入了，已經執行");
  });

  test("關掉視窗後繼續執行；重開之後接回狀態和主控台", async () => {
    const [java] = running(home);
    const closing = app.close();
    await screen.shows("伺服器還在執行");
    await screen.shot("closing");
    await screen.click("關閉，讓它繼續");
    await closing;
    await sleep(500);
    expect(running(home)).toEqual([java]);

    await start();
    await screen.shows("執行中");
    await screen.shot("list");
    await app.page.eval(`[...document.querySelectorAll("#panel-servers button")].find((b) => b.textContent.includes("我的伺服器")).click()`);
    await screen.shows("可以加入了，已經執行");
    await screen.click("主控台");
    await screen.shows("收到：say 還活著");
    await screen.click("停止");
    await until("Java 結束", () => running(home).length === 0);
    await screen.wait("狀態變成停止", `[...document.querySelectorAll("#panel-servers button")].some((b) => b.textContent === "啟動" && !b.hidden && !b.disabled)`);
    await screen.click("總覽");
    await screen.shows("停止了");
    await screen.shot("stopped");
  });

  test("只用鍵盤也能啟動", async () => {
    const focused = () => app.page.eval<string>(`document.activeElement?.textContent ?? ""`);
    await app.page.eval(`document.querySelector("#tab-servers").focus()`);
    for (let left = 12; (await focused()) !== "啟動"; left--) {
      if (left === 0) throw new Error(`按 Tab 到不了「啟動」，停在：${await focused()}`);
      await app.page.key("Tab");
    }
    await app.page.key("Enter");
    await screen.shows("可以加入了，已經執行");
    expect(running(home)).toHaveLength(1);
  });

  test("沒有說明過時，可以停止伺服器再關閉", async () => {
    await app.page.eval(`localStorage.removeItem("servers-background-noticed")`);
    const closing = app.close();
    await screen.shows("伺服器還在執行");
    await screen.click("停止伺服器再關閉");
    await closing;
    expect(running(home)).toEqual([]);
    const [id] = readdirSync(join(home, "servers"));
    const events = readFileSync(join(home, "servers", id, "events.jsonl"), "utf8").trim().split("\n").map((line) => JSON.parse(line).what);
    expect(events.at(-1)).toBe("stopped");
  });
});

test("沒有開這個功能的建置看不到分頁，也不能在背景執行", () => {
  cargo("build", "-q", "-p", "anvilkit", "--features", "custom-protocol");
  const built = join(JSON.parse(cargo("metadata", "--format-version=1", "--no-deps")).target_directory, "debug/anvilkit.exe");
  const bytes = readFileSync(built);
  expect(bytes.includes("server_accept_eula")).toBe(false);
  expect(bytes.includes("anvilkit-server-")).toBe(false);
}, 600_000);
