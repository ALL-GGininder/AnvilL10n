// 用遠端偵錯協定（CDP）操作 Edge 或主程式的 WebView2 視窗。只用 Node 內建的 WebSocket。
import { type ChildProcess, execFile, execFileSync, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { PNG } from "pngjs";

const EDGE = [process.env["ProgramFiles(x86)"], process.env.ProgramFiles]
  .map((folder) => join(folder ?? "", "Microsoft/Edge/Application/msedge.exe"))
  .find(existsSync);

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/** Windows 一時不給連線，不是頁面的問題。在 GitHub 和自己的電腦各遇過一次；連接埠只用了一百個左右，原因不明。 */
const REFUSED = "net::ERR_NO_BUFFER_SPACE";

export class Page {
  #id = 0;
  #socket: WebSocket;
  #waiting = new Map<number, (message: any) => void>();
  /** 主控台的錯誤與沒有接住的例外。 */
  readonly errors: string[] = [];
  /** `answerIpc` 代替主程式回答的 command。 */
  #answers = new Map<string, (args: any) => unknown>();

  private constructor(socket: WebSocket) {
    this.#socket = socket;
    socket.onmessage = ({ data }) => {
      const message = JSON.parse(data);
      if (message.id) this.#waiting.get(message.id)?.(message);
      else if (message.method === "Runtime.bindingCalled" && message.params.name === "askTest") void this.#answer(JSON.parse(message.params.payload));
      else if (message.method === "Runtime.exceptionThrown") this.errors.push(message.params.exceptionDetails.exception?.description ?? "例外");
      else if (message.method === "Runtime.consoleAPICalled" && message.params.type === "error") this.errors.push(JSON.stringify(message.params.args[0]));
      else if (message.method === "Log.entryAdded" && message.params.entry.level === "error") this.errors.push([message.params.entry.text, message.params.entry.url].filter(Boolean).join(" "));
    };
  }

  /** `portFile` 是瀏覽器寫下連接埠的檔案。 */
  static async connect(portFile: string): Promise<Page> {
    for (let left = 200; left > 0; left--, await sleep(100)) {
      try {
        const port = readFileSync(portFile, "utf8").split("\n")[0];
        const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json() as { type: string; webSocketDebuggerUrl: string }[];
        const found = list.find((page) => page.type === "page");
        if (!found) continue;
        const socket = new WebSocket(found.webSocketDebuggerUrl);
        await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
        const page = new Page(socket);
        for (const domain of ["Runtime", "Log", "Page"]) await page.send(`${domain}.enable`);
        return page;
      } catch { /* 還沒準備好 */ }
    }
    throw new Error("20 秒內連不上瀏覽器的偵錯連線");
  }

  /**
   * 代替主程式回答一個 command，用在 Windows 的選擇視窗這種測試按不到的地方。
   * 主程式不必為了測試另外開後門；其他 command 照常送到主程式。
   *
   * Tauri 用頁面的 fetch 呼叫主程式，所以換掉 fetch。不用偵錯連線的攔截（Fetch.enable）：
   * WebView2 要過一下才開始攔截這個網址，之前的呼叫會真的打開 Windows 的視窗。
   */
  async answerIpc(command: string, answer: (args: any) => unknown): Promise<void> {
    if (this.#answers.size === 0) {
      await this.send("Runtime.addBinding", { name: "askTest" });
      await this.eval(`(() => {
        const send = window.fetch;
        const waiting = window.testAnswers = { commands: [], done: new Map() };
        window.fetch = (url, init) => {
          const command = String(url).split("ipc.localhost/")[1];
          if (!waiting.commands.includes(command)) return send(url, init);
          const id = crypto.randomUUID();
          return new Promise((done) => {
            waiting.done.set(id, (body) => done(new Response(body, { headers: { "Content-Type": "application/json", "Tauri-Response": "ok" } })));
            window.askTest(JSON.stringify({ id, command, args: JSON.parse(init.body) }));
          });
        };
      })()`);
    }
    this.#answers.set(command, answer);
    await this.eval(`window.testAnswers.commands.push(${JSON.stringify(command)})`);
  }

  async #answer({ id, command, args }: { id: string; command: string; args: any }): Promise<void> {
    const body = JSON.stringify(this.#answers.get(command)!(args) ?? null);
    await this.eval(`window.testAnswers.done.get(${JSON.stringify(id)})(${JSON.stringify(body)})`);
  }

  send(method: string, params: object = {}): Promise<any> {
    const id = ++this.#id;
    return new Promise((resolve, reject) => {
      const late = setTimeout(() => {
        this.#waiting.delete(id);
        reject(new Error(`瀏覽器 20 秒沒有回應：${method} ${JSON.stringify(params).slice(0, 120)}`));
      }, 20_000);
      this.#waiting.set(id, (message) => {
        clearTimeout(late);
        this.#waiting.delete(id);
        if (message.error) reject(new Error(`${method}：${message.error.message}`));
        else resolve(message.result);
      });
      this.#socket.send(JSON.stringify({ id, method, params }));
    });
  }

  async eval<T = unknown>(script: string): Promise<T> {
    const { result, exceptionDetails } = await this.send("Runtime.evaluate", { expression: script, awaitPromise: true, returnByValue: true, userGesture: true });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? JSON.stringify(exceptionDetails.exception?.value) ?? exceptionDetails.text);
    return result.value;
  }

  /** 等兩次畫面更新。 */
  async settle(): Promise<void> {
    await this.eval("new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => done(0))))");
  }

  /**
   * 開啟元件總表的一頁，`width`、`height` 是實體像素。縮放在啟動瀏覽器時指定：
   * 用 CDP 模擬的縮放，排版的進位方式和真的 Windows 縮放不同，量出來不準。
   */
  async open(url: string, width = 1280, height = 720): Promise<void> {
    const zoom = await this.eval<number>("devicePixelRatio");
    await this.send("Emulation.setDeviceMetricsOverride", { width: Math.ceil(width / zoom), height: Math.ceil(height / zoom), deviceScaleFactor: 0, mobile: false });
    await this.navigate(url);
  }

  /**
   * 開啟元件總表的一頁，等它準備好。視窗大小不變。
   *
   * 一頁有幾十個檔案，少一個就永遠不會好。只有 Windows 一時不給連線時重新載入，最多兩次；其他錯誤都留著。
   */
  async navigate(url: string): Promise<void> {
    await this.send("Page.bringToFront");
    for (let again = 2; ; again--) {
      const before = this.errors.length;
      const refused = () => again > 0 && this.errors.slice(before).some((error) => error.includes(REFUSED));
      await this.eval("window.ready = false").catch(() => {});
      await this.send("Page.navigate", { url });
      let ready = false;
      for (let left = 400; left > 0 && !ready && !refused(); left--) {
        ready = await this.eval<boolean>("window.ready === true").catch(() => false);
        if (!ready) await sleep(50);
      }
      if (ready) await this.settle();
      if (!refused()) {
        if (ready) return;
        throw new Error(`20 秒內沒有準備好：${url}\n${this.errors.join("\n")}`);
      }
      console.warn(`重新載入 ${url}：${this.errors.splice(before).join("\n")}`);
      await sleep(500);
    }
  }

  async screenshot(): Promise<PNG> {
    const { data } = await this.send("Page.captureScreenshot", { format: "png" });
    return PNG.sync.read(Buffer.from(data, "base64"));
  }

  async key(key: string, shift = false): Promise<void> {
    const codes: Record<string, number> = { Tab: 9, Enter: 13, Escape: 27, " ": 32, PageUp: 33, PageDown: 34, End: 35, Home: 36, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, F2: 113, Backspace: 8 };
    const text = key === "Enter" ? "\r" : key.length === 1 ? key : undefined;
    const common = { key, code: key === " " ? "Space" : key, windowsVirtualKeyCode: codes[key] ?? key.toUpperCase().charCodeAt(0), modifiers: shift ? 8 : 0 };
    await this.send("Input.dispatchKeyEvent", { type: text ? "keyDown" : "rawKeyDown", text, ...common });
    await this.send("Input.dispatchKeyEvent", { type: "keyUp", ...common });
    await this.settle();
  }

  /** 一次輸入一段字，和輸入法送出的方式相同。 */
  async type(text: string): Promise<void> {
    await this.send("Input.insertText", { text });
    await this.settle();
  }

  async mouse(type: "mousePressed" | "mouseMoved" | "mouseReleased", x: number, y: number): Promise<void> {
    const button = type === "mouseMoved" ? "none" : "left";
    await this.send("Input.dispatchMouseEvent", { type, x, y, button, buttons: type === "mouseReleased" ? 0 : 1, clickCount: type === "mouseMoved" ? 0 : 1 });
  }

  close(): void {
    this.#socket.close();
  }
}

export interface Browser {
  page: Page;
  pid: number;
  /** 關閉視窗，等程式自己結束。 */
  close(): Promise<void>;
  /** 關閉，並刪掉它的暫存資料夾。 */
  stop(): Promise<void>;
}

/** 啟動的程序常常把工作交給另一個 Edge 就先結束，所以不能看它還在不在，一律從連線要求關閉。 */
async function closeEdge(child: ChildProcess, page: Page): Promise<void> {
  await Promise.race([page.send("Browser.close").catch(() => {}), sleep(5000)]);
  await close(child, page, () => {});
}
/** 和按視窗的關閉鈕一樣（WM_CLOSE）。不加 /F，主程式才會走正常的結束流程。 */
const closeApp = (child: ChildProcess, page: Page) => close(child, page, () => execFile("taskkill", ["/PID", String(child.pid)], () => {}));

/** 縮小或還原主程式的視窗，和按標題列的按鈕一樣。 */
export function resizeWindow(pid: number, how: "minimize" | "restore"): void {
  const type = `using System; using System.Runtime.InteropServices; public static class W {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string type, string title);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll")] static extern bool ShowWindowAsync(IntPtr window, int how);
    public static void Show(uint wanted, int how) {
      for (IntPtr h = IntPtr.Zero; (h = FindWindowEx(IntPtr.Zero, h, "Tauri Window", null)) != IntPtr.Zero;) {
        uint pid; GetWindowThreadProcessId(h, out pid); if (pid == wanted) { ShowWindowAsync(h, how); return; }
      }
      throw new Exception("window not found");
    } }`;
  execFileSync("powershell.exe", ["-NoProfile", "-Command", `$ErrorActionPreference = "Stop"; Add-Type -TypeDefinition '${type}'; [W]::Show(${pid}, ${how === "minimize" ? 6 : 9})`]);
}

/** 關閉自己開的程式。主程式最多等元件 10 秒，超過 15 秒還沒結束就是有問題。 */
async function close(child: ChildProcess, page: Page, ask: () => void): Promise<void> {
  if (child.exitCode === null) {
    const exited = new Promise<boolean>((done) => child.once("exit", () => done(true)));
    ask();
    const ended = await Promise.race([exited, sleep(15_000).then(() => false)]);
    if (!ended) {
      child.kill();
      page.close();
      throw new Error("要求關閉後 15 秒，程式還沒有結束，已強制停止。");
    }
  }
  page.close();
}

async function stop(closing: Promise<void>, folder: string): Promise<void> {
  await closing;
  // 子程序晚一點才放開檔案。
  for (let left = 20; left > 0; left--, await sleep(250)) {
    try { return rmSync(folder, { recursive: true, force: true }); } catch { /* 再試 */ }
  }
}

/** 在背景開一個乾淨的 Edge。`zoom` 是 Windows 縮放（1.25＝125%）。 */
export async function openEdge(zoom = 1): Promise<Browser> {
  if (!EDGE) throw new Error("找不到 Microsoft Edge");
  const folder = mkdtempSync(join(tmpdir(), "anvilkit-edge-"));
  const child = spawn(EDGE, [
    "--headless=new", "--disable-gpu", "--no-first-run", "--no-default-browser-check", "--disable-sync",
    // 電腦上預先安裝的擴充功能會自己開歡迎分頁，把測試的分頁蓋到背景，畫面就不再更新。
    "--disable-extensions", "--disable-component-extensions-with-background-pages",
    "--remote-debugging-port=0", `--force-device-scale-factor=${zoom}`, `--user-data-dir=${folder}`, "about:blank",
  ], { stdio: "ignore" });
  const page = await Page.connect(join(folder, "DevToolsActivePort"));
  return { page, pid: child.pid!, close: () => closeEdge(child, page), stop: () => stop(closeEdge(child, page), folder) };
}

/** 開啟主程式的視窗。沒有打包介面的開發版會連到開發伺服器。`folder` 是它的資料夾，結束時會刪掉。 */
export async function openApp(exe: string, env: Record<string, string> = {}, folder = mkdtempSync(join(tmpdir(), "anvilkit-app-"))): Promise<Browser> {
  // 視窗被別的程式整個蓋住時，平常會停止繪圖，也收不到滑鼠移動；測試時不要停，才能一邊用電腦一邊測。
  const args = "--remote-debugging-port=0 --disable-backgrounding-occluded-windows --force-color-profile=srgb";
  // 同一個資料夾一次只能有一個 WebView2。主程式結束後，它的瀏覽器還要一下子才結束，新的會等它：平常 0.3 秒，
  // 電腦很忙時量到 14 秒。這段不是主程式開啟的時間，所以先等完再開；開啟的時限不變。
  const inUse = join(folder, "webview/EBWebView/lockfile");
  for (let left = 600; existsSync(inUse); left--, await sleep(100)) {
    if (left === 0) throw new Error(`上一次的瀏覽器 60 秒還沒有結束：${folder}`);
  }
  const portFile = join(folder, "webview/EBWebView/DevToolsActivePort");
  rmSync(portFile, { force: true }); // 上次開啟留下來的連接埠已經不能用了
  const child = spawn(exe, [], { stdio: "ignore", env: { ...process.env, ANVILKIT_HOME: folder, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: args, ...env } });
  // 連不上時也要關掉，不留下沒人管的視窗。
  const page = await Page.connect(portFile).catch((error: Error) => {
    // 說明走到哪一步，才分得出是主程式沒開好、WebView2 沒開好，還是連不上。
    const step = child.exitCode !== null ? `主程式已經結束（${child.exitCode}）`
      : !existsSync(join(folder, "webview")) ? "主程式還沒有開始建立視窗"
      : !existsSync(portFile) ? "WebView2 還沒有打開偵錯連線" : "有連接埠，但是連不上頁面";
    // 上一個視窗的 WebView2 還沒結束，或電腦太忙時，從開始的時間看得出來。
    const programs = spawnSync("powershell", ["-NoProfile", "-Command", `[Console]::OutputEncoding = [Text.Encoding]::UTF8; Get-CimInstance Win32_Process -Filter "Name='anvilkit.exe' OR Name='msedgewebview2.exe'" | ForEach-Object { "$($_.ProcessId) ← $($_.ParentProcessId) $($_.CreationDate.ToString('HH:mm:ss.f')) $($_.Name) $([regex]::Match($_.CommandLine, '--type=\\S+'))" }; "現在 $((Get-Date).ToString('HH:mm:ss.f'))，CPU $((Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average)%"`], { encoding: "utf8" }).stdout;
    child.kill();
    throw new Error(`${error.message}：${step}（主程式是 ${child.pid}）\n${programs}`);
  });
  return { page, pid: child.pid!, close: () => closeApp(child, page), stop: () => stop(closeApp(child, page), folder) };
}
