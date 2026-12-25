// 在主程式的視窗裡管理伺服器：`npm run test:app -- servers`。
//
// Mojang 由本機的假網站扮演，Java 由假伺服器扮演，所以不需要網路，也沒有真的同意任何 EULA。
import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { randomBytes } from "node:crypto";
import { type Server, createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, test } from "vitest";
import { type Browser, openApp } from "./browser";
import { writeFakeGame, zip } from "./fake-game";
import { STYLES, cargo, root } from "./host";
import { Screen, alive, invoke, sleep } from "./screen";

const sha1 = (bytes: Buffer) => createHash("sha1").update(bytes).digest("hex");
const LANG = { "commands.stop.stopping": "要關門了", "multiplayer.player.joined": "歡迎 %s 光臨", "multiplayer.player.left": "%s 回家了",
  "commands.save.disabled": "先不要存", "commands.save.enabled": "可以存了", "commands.save.success": "存好了", "commands.save.failed": "存不了", "commands.save.alreadyOn": "本來就可以存", "commands.save.alreadyOff": "本來就不存",
};

let base = "";
let exe = "";
let site: Server;
const env: Record<string, string> = {};
/** 假的 Google；說一句「欄位 內容」，回答雲端裡有哪些 zip 和在不在垃圾桶。 */
let google: ChildProcess;
let tell: (line: string) => Promise<[string, boolean][]>;
/** 假網站被要過哪些檔案。 */
const asked: string[] = [];

beforeAll(async () => {
  execFileSync("npm run build:ui", { cwd: root, shell: true, stdio: "ignore" });
  cargo("build", "-q", "-p", "anvilkit", "--features", "custom-protocol");
  cargo("build", "-q", "-p", "anvilkit-server", "--bin", "fake-server", "--bin", "fake-google");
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
  // Paper：26.4.1 只有測試版。
  const build = (id: number, channel: string) => ({ id, channel, downloads: { "server:default": { checksums: { sha256: "0".repeat(64) }, size: 1, url: `${url}/paper.jar` } } });
  files.set("/versions", Buffer.from(JSON.stringify({ versions: ["26.4.1", "1.21.11"].map((id) => ({ version: { id } })) })));
  files.set("/versions/26.4.1/builds", Buffer.from(JSON.stringify([build(90, "BETA")])));
  files.set("/versions/1.21.11/builds", Buffer.from(JSON.stringify([build(133, "STABLE")])));
  files.set("/version_manifest_v2.json", Buffer.from(JSON.stringify({ versions })));
  google = spawn(join(built, "fake-google.exe"), { stdio: ["pipe", "pipe", "inherit"] });
  const lines = createInterface({ input: google.stdout! })[Symbol.asyncIterator]();
  const read = async () => (await lines.next()).value as string;
  env.ANVILKIT_GOOGLE = await read();
  tell = async (line) => { google.stdin!.write(`${line}\n`); return JSON.parse(await read()); };
  Object.assign(env, { ANVILKIT_MOJANG: url, ANVILKIT_PAPER: url, ANVILKIT_JAVA: join(built, "fake-server.exe") });
}, 600_000);

afterAll(async () => {
  site?.close();
  google?.kill();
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
    // 不經過畫面，直接呼叫主程式也一樣。
    const [id] = readdirSync(join(home, "servers"));
    await expect(invoke(app.page, "server_start", { id })).rejects.toThrow("EULA");
    expect(existsSync(join(files, "ran.txt"))).toBe(false);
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
    // 執行中不能改的，直接呼叫主程式也會被拒絕。
    const [id] = readdirSync(join(home, "servers"));
    const refused: [string, object][] = [
      ["server_addon_add", { id, paths: [] }], ["server_addon_toggle", { id, file: "a.jar", on: false }], ["server_addon_remove", { id, file: "a.jar" }],
      ["server_world_switch", { id, world: "a" }], ["server_remove", { id }],
    ];
    for (const [command, args] of refused) await expect(invoke(app.page, command, args), command).rejects.toThrow("停止");
  });

  test("關掉視窗後繼續執行；重開之後接回狀態和主控台", async () => {
    const [java] = running(home);
    const closing = app.close();
    await screen.shows("伺服器還在執行");
    await screen.shot("closing");
    await screen.press("讓它繼續");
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

  test("每一頁在一般和最小的視窗都排得下", async () => {
    await screen.click("停止");
    await until("Java 結束", () => running(home).length === 0);
    // 換成 Fabric，每一頁都放一些長的內容。
    const [id] = readdirSync(join(home, "servers"));
    const folder = join(home, "servers", id);
    const files = join(folder, "files");
    const config = JSON.parse(readFileSync(join(folder, "server.json"), "utf8"));
    writeFileSync(join(folder, "server.json"), JSON.stringify({ ...config, core: "fabric" }));
    const level = Buffer.concat([Buffer.from([10, 0, 0, 10, 0, 4]), Buffer.from("Data"), Buffer.from([3, 0, 11]), Buffer.from("DataVersion"), Buffer.from([0, 0, 18, 63, 0, 0])]);
    for (const name of ["world", "名稱很長很長的第二個世界 Second World With A Long Name"]) {
      mkdirSync(join(files, name, "datapacks"), { recursive: true });
      writeFileSync(join(files, name, "level.dat"), level);
    }
    const meta = Buffer.from(JSON.stringify({ pack: { description: "自編的資料包，說明寫得很長很長，看看會不會超出視窗的寬度，或是把後面的按鈕擠出去", pack_format: 48 } }));
    writeFileSync(join(files, "world", "datapacks", "檔名很長很長的資料包 a-very-long-data-pack-name-v1.2.3.zip"), zip({ "pack.mcmeta": meta }));
    mkdirSync(join(files, "mods"), { recursive: true });
    const mod = (about: object) => zip({ "fabric.mod.json": Buffer.from(JSON.stringify(about)) });
    writeFileSync(join(files, "mods", "a-very-long-mod-file-name-1.21.11-fabric-1.2.3+build.456.jar"), mod({ id: "a", name: "名稱很長的自編模組 Made Up Mod With A Long Name", version: "1.2.3+build.456", depends: { minecraft: ">=1.21.11", "fabric-api": "*", "another-library": "*" } }));
    writeFileSync(join(files, "mods", "client.jar"), mod({ id: "b", name: "只給玩家的", environment: "client" }));
    writeFileSync(join(files, "mods", "壞的.jar"), "x");
    const deaths = [{ time: 1_766_000_000, player: "Alex", key: "death.attack.mob", args: ["Alex", "Zombie"], text: "Alex was slain by Zombie", place: { dimension: "minecraft:the_nether", x: -12345, y: 64, z: 29999999 } }];
    writeFileSync(join(folder, "deaths.jsonl"), deaths.map((one) => JSON.stringify(one)).join("\n") + "\n");
    writeFileSync(join(files, "whitelist.json"), JSON.stringify([{ uuid: "0-0", name: "Alex" }, { uuid: "0-1", name: "Sixteen_Letters_" }]));
    await screen.wait("種類變成 Fabric", `[...document.querySelectorAll("#panel-servers button")].some((b) => b.textContent === "模組" && !b.hidden)`);

    const fits = async (what: string) => {
      const out = await app.page.eval<string[]>(`(() => {
        const root = document.querySelector("dialog") ?? document.querySelector("#panel-servers");
        const wide = [...root.querySelectorAll("button, input, .t")].filter((n) => n.offsetParent && n.textContent + (n.value ?? "")).filter((n) => { const r = n.getBoundingClientRect(); return r.width > 0 && (r.left < -1 || r.right > innerWidth + 1); });
        // 左邊的選單不能蓋住右邊。
        const left = document.querySelector("#panel-servers .kit-at-left")?.getBoundingClientRect().right ?? 0;
        const under = document.querySelector("dialog") ? [] : [...document.querySelectorAll("#panel-servers .kit-deck button, #panel-servers .kit-deck .t")].filter((n) => n.offsetParent && n.getBoundingClientRect().width > 0 && n.getBoundingClientRect().left < left - 1);
        return [...wide, ...under].map((n) => n.textContent || n.value);
      })()`);
      expect(out, what).toEqual([]);
    };
    const zoom = await app.page.eval<number>("devicePixelRatio");
    for (const [size, width, height] of [["一般", 1280, 800], ["最小", 960, 540]] as const) {
      const [w, h] = [Math.ceil(width / zoom), Math.ceil(height / zoom)];
      await app.page.send("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: 0, mobile: false });
      await screen.wait("視窗大小", `innerWidth === ${w} && innerHeight === ${h}`);
      for (const page of ["總覽", "主控台", "設定", "玩家", "備份", "世界", "資料包與資源包", "模組", "死亡紀錄"]) {
        await screen.click(page);
        await sleep(500);
        await screen.shot(`${size}-${page}`);
        await fits(`${size} ${page}`);
      }
      await screen.click("備份");
      await screen.click("換成 Paper");
      await screen.shows("備份並更換");
      await sleep(500);
      await screen.shot(`${size}-換成 Paper`);
      await fits(`${size} 換成 Paper`);
      await screen.click("取消");
      await screen.click("返回");
      await screen.click("建立伺服器");
      await screen.shows("遊戲版本");
      await screen.shot(`${size}-建立`);
      await fits(`${size} 建立`);
      await screen.click("返回");
      await screen.shows("你的伺服器");
      await app.page.eval(`[...document.querySelectorAll("#panel-servers button")].find((b) => b.textContent.includes("我的伺服器")).click()`);
      await screen.shows("最近的事件");
    }
    await app.page.send("Emulation.clearDeviceMetricsOverride", {});
    writeFileSync(join(folder, "server.json"), JSON.stringify(config));
    rmSync(join(files, "mods"), { recursive: true });
    await screen.click("總覽");
    await screen.click("啟動");
    await screen.shows("可以加入了，已經執行");
  });

  test("連結 Google、上傳、從雲端還原、中斷連結", async () => {
    const [id] = readdirSync(join(home, "servers"));
    const folder = join(home, "servers", id);
    const region = join(folder, "files", "world", "region");
    mkdirSync(region, { recursive: true });
    const first = randomBytes(1_500_000);
    writeFileSync(join(region, "r.0.0.mca"), first);
    const known = await tell("login deny");
    await screen.click("備份");
    const choose = async (from: string, to: string) => {
      await screen.click(from);
      await app.page.eval(`[...document.querySelectorAll("[role=option]")].find((node) => node.textContent.includes(${JSON.stringify(to)})).click()`);
      await app.page.settle();
    };
    await screen.shows("備份存到哪裡");
    await choose("本機", "登入 Google");
    await screen.shows("只看得到自己放上去的備份");
    await screen.shot("google-ask");
    await screen.click("開啟瀏覽器登入");
    await screen.shows("沒有得到你的同意");
    await screen.click("知道了");
    await tell("login ok");
    await choose("本機", "登入 Google");
    await screen.click("開啟瀏覽器登入");
    await screen.shows("someone@example.com 的 Google 雲端硬碟");
    // 關掉說明之後才按得到後面的按鈕。
    await screen.wait("彈窗關掉", `document.querySelector("dialog") === null`);
    await tell("slow 1500");
    await screen.click("馬上備份");
    await screen.shows("正在上傳到 Google");
    await screen.shot("google-uploading");
    await screen.click("停止上傳");
    await screen.shows("還沒放到 Google");
    await screen.shot("google-waiting");
    await tell("slow 0");
    await screen.click("現在上傳");
    await screen.shows("在兩邊");
    writeFileSync(join(region, "r.0.0.mca"), randomBytes(1_500_000));
    await screen.click("馬上備份");
    // 新的確認放好之後，本機只留新的那一份。
    await screen.shows("在雲端", 30_000);
    // 新放的排在後面。兩種風格的檔名可能相同，所以不能用名稱分。
    const zips = (await tell("look")).slice(known.length);
    expect(zips.map(([, trashed]) => trashed)).toEqual([false, false]);
    await screen.shot("google-list");
    await app.page.eval(`document.querySelector("#panel-servers [aria-label='備份']")?.scrollTo(0, 1e6)`);

    await screen.click("停止");
    await until("Java 結束", () => running(home).length === 0);
    await screen.wait("可以還原", `[...document.querySelectorAll("#panel-servers button")].filter((b) => b.textContent === "還原").every((b) => !b.disabled)`);
    await app.page.eval(`[...document.querySelectorAll("#panel-servers button")].filter((b) => b.textContent === "還原").at(-1).click()`);
    await screen.shows("這一份只在 Google");
    await screen.click("還原");
    await screen.shows("還原好了");
    expect(readFileSync(join(region, "r.0.0.mca")).equals(first)).toBe(true);
    await screen.wait("彈窗關掉", `document.querySelector("dialog") === null`);
    await screen.click("中斷連結");
    await screen.shows("雲端硬碟裡的備份不會刪除");
    await screen.click("中斷連結");
    await screen.shows("還沒有連結 Google 帳號");
    await screen.shot("google-unlinked");
    expect(existsSync(join(home, "google.bin"))).toBe(false);
    await choose("雲端硬碟（登入 Google）", "本機");
    await screen.shows("放在 ");
    await screen.click("啟動");
    await screen.shows("執行中");
  });

  test("沒有說明過時，可以停止伺服器再關閉", async () => {
    await app.page.eval(`localStorage.removeItem("servers-background-noticed")`);
    const closing = app.close();
    await screen.shows("伺服器還在執行");
    await screen.press("停止再關閉");
    await closing;
    expect(running(home)).toEqual([]);
    const [id] = readdirSync(join(home, "servers"));
    const events = readFileSync(join(home, "servers", id, "events.jsonl"), "utf8").trim().split("\n").map((line) => JSON.parse(line).what);
    expect(events.at(-1)).toBe("stopped");
  });
});
