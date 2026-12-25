//! T0 的四項試驗（計畫 6.2）：執行檔大小、記憶體、自訂協定的貼圖、stdio 轉送。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::Duration;

use anvilkit_component::{HOME_ENV, Home, LOCK};
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::proc::{Memory, descendants, is_running, memory, wait_until};
use crate::{Outcome, Report, cdp, ensure, fake};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const SIZE_LIMIT: u64 = 10_000_000;
const IDLE: Duration = Duration::from_secs(30);
const MEMORY_RUNS: usize = 3;
/// 元件要在這之內跟著結束（計畫 3.2）。
const EXIT_LIMIT: Duration = Duration::from_secs(10);
const NOT_INSTALLED: &str = "請先在工具包裡安裝翻譯元件";
/// 自編文字，確認轉送時沒有改到編碼和跳脫字元。
const SAMPLE: &str = "測試告示牌：小心階梯 §6★ 😀 \"引號\" \\ 換行\n第二行";

pub fn run(exe: &Path, with_claude: bool, report: &mut Report) {
    if !exe.is_file() {
        report.check("找到 release 版", || Err(format!("沒有 {}，請先執行 npm run pack", exe.display()).into()));
        return;
    }
    report.check("執行檔大小", || size(exe));
    report.check("自訂協定的圖片當 WebGL2 貼圖", || texture(exe));
    report.check("mcp map 轉送給子程序", || forward(exe));
    report.check("mcp map 在元件沒安裝時的回覆", || not_installed(exe));
    report.check("mcp map 被強制結束時，子程序跟著結束", || killed(exe));
    report.check("mcp items 能連上", || items(exe));
    if with_claude {
        report.check("Claude Code 呼叫測試工具", || claude(exe));
    }
    report.check("閒置記憶體", || idle_memory(exe));
}

/// 每一項都用全新的程式資料夾和假遊戲。
struct Sandbox {
    dir: TempDir,
}

impl Sandbox {
    fn new() -> Result<Self> {
        let dir = tempfile::Builder::new().prefix("anvilkit 驗收 ").tempdir()?;
        fake::game(&dir.path().join("game"))?;
        Ok(Self { dir })
    }

    fn home(&self) -> Home {
        Home::at(self.dir.path().join("home"))
    }

    /// `PATH` 只留系統資料夾，確認不依賴開發工具的 DLL。
    fn environment(&self) -> Vec<(&'static str, PathBuf)> {
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default()).join("System32");
        vec![
            (HOME_ENV, self.home().path().into()),
            ("ANVILKIT_MINECRAFT", self.dir.path().join("game")),
            ("PATH", system),
        ]
    }

    fn command(&self, exe: &Path) -> Command {
        let mut command = Command::new(exe);
        command.envs(self.environment());
        command
    }
}

/// 開著的視窗。離開時關閉，並等 WebView2 的程序全部結束，暫存資料夾才刪得掉。
struct Window {
    child: Child,
}

impl Drop for Window {
    fn drop(&mut self) {
        let children = descendants(self.child.id());
        let _ = self.child.kill();
        let _ = self.child.wait();
        wait_until(Duration::from_secs(10), || children.iter().all(|p| !is_running(p.id)));
    }
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

fn size(exe: &Path) -> Outcome {
    let main = fs::metadata(exe)?.len();
    let loader = fs::metadata(exe.with_file_name("WebView2Loader.dll"))
        .map_err(|_| "旁邊沒有 WebView2Loader.dll，程式會打不開")?
        .len();
    ensure!(main + loader <= SIZE_LIMIT, "{main}＋{loader} 位元組，超過 {SIZE_LIMIT}");
    Ok(format!("anvilkit.exe {main} 位元組（{}），WebView2Loader.dll {loader} 位元組", mb(main)))
}

fn idle_memory(exe: &Path) -> Outcome {
    let mut lines = Vec::new();
    for _ in 0..MEMORY_RUNS {
        let sandbox = Sandbox::new()?;
        let window = Window { child: sandbox.command(exe).spawn()? };
        let id = window.child.id();
        sleep(IDLE);
        let main = memory(id).ok_or("主程式已經結束")?;
        let children = descendants(id);
        let webview: Vec<_> = children.iter().filter(|p| p.name == "msedgewebview2.exe").collect();
        ensure!(webview.len() >= 3, "只找到 {} 個 WebView2 程序，視窗可能沒有開成功", webview.len());
        ensure!(webview.len() == children.len(), "有 WebView2 以外的子程序：{children:?}");
        let mut total = Memory::default();
        for process in &webview {
            total += memory(process.id).ok_or("WebView2 程序中途結束")?;
        }
        lines.push(format!(
            "主程式 私人 {}／工作集 {}；WebView2 {} 個程序 私人 {}／工作集 {}",
            mb(main.private),
            mb(main.working_set),
            webview.len(),
            mb(total.private),
            mb(total.working_set)
        ));
    }
    Ok(format!("\n      {}", lines.join("\n      ")))
}

/// 用兩種載入方式和兩種讀回方式，各自取得整張圖的像素。
const TEXTURE_SCRIPT: &str = r##"(async () => {
  const image = new Image();
  image.crossOrigin = "anonymous";
  image.src = URL_HERE;
  await image.decode();
  const blob = await (await fetch(URL_HERE)).blob();
  const bitmap = await createImageBitmap(blob, { premultiplyAlpha: "none", colorSpaceConversion: "none" });
  const result = { width: image.width, height: image.height, reads: {} };
  for (const [name, source] of Object.entries({ image, bitmap })) {
    const gl = document.createElement("canvas").getContext("webgl2");
    const { width, height } = source;
    const target = (upload) => {
      const texture = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, texture);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
      upload();
      return texture;
    };
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL, gl.NONE);
    const original = target(() => gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, source));
    const drawn = target(() => gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA8, width, height));
    const read = (texture, draw) => {
      gl.bindFramebuffer(gl.FRAMEBUFFER, gl.createFramebuffer());
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0);
      draw();
      const pixels = new Uint8Array(width * height * 4);
      gl.readPixels(0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
      return [...pixels];
    };
    result.reads[name + "／直接讀貼圖"] = read(original, () => {});
    result.reads[name + "／著色器取樣"] = read(drawn, () => {
      const shader = (type, code) => {
        const s = gl.createShader(type);
        gl.shaderSource(s, "#version 300 es\nprecision highp float;" + code);
        gl.compileShader(s);
        return s;
      };
      const program = gl.createProgram();
      gl.attachShader(program, shader(gl.VERTEX_SHADER,
        "void main() { gl_Position = vec4(vec2(gl_VertexID % 2, gl_VertexID / 2) * 4.0 - 1.0, 0, 1); }"));
      gl.attachShader(program, shader(gl.FRAGMENT_SHADER,
        "uniform sampler2D t; out vec4 c; void main() { c = texelFetch(t, ivec2(gl_FragCoord.xy), 0); }"));
      gl.linkProgram(program);
      if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program));
      gl.useProgram(program);
      gl.bindTexture(gl.TEXTURE_2D, original);
      gl.viewport(0, 0, width, height);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    });
    const error = gl.getError();
    if (error !== gl.NO_ERROR) throw new Error("WebGL 錯誤 " + error);
    const info = gl.getExtension("WEBGL_debug_renderer_info");
    result.renderer = info ? gl.getParameter(info.UNMASKED_RENDERER_WEBGL) : "";
  }
  return result;
})()"##;

fn texture(exe: &Path) -> Outcome {
    let sandbox = Sandbox::new()?;
    let _window = Window { child: sandbox.command(exe).env(cdp::ENABLE.0, cdp::ENABLE.1).spawn()? };
    let mut page = cdp::Page::connect(&sandbox.home().webview())?;
    // 介面有畫出來，而且 Rust 讀到了假遊戲。
    // 使用中的遊戲版本寫在齒輪的設定裡。
    page.wait_for("document.querySelector('.kit-top > button')?.title === '設定'")?;
    page.wait_for(&format!(
        "(document.querySelector('dialog') ?? document.querySelector('.kit-top > button').click(), document.querySelector('dialog').innerText.includes('使用遊戲 {}'))",
        fake::GAME_VERSION
    ))?;

    let url = |path: &str| format!("http://mcasset.localhost/latest/{path}");
    let script = TEXTURE_SCRIPT.replace("URL_HERE", &json!(url(fake::TEXTURE)).to_string());
    let result = page.eval(&script)?;
    ensure!((&result["width"], &result["height"]) == (&json!(fake::SIZE.0), &json!(fake::SIZE.1)), "尺寸不對");
    let expected = fake::pixels();
    let reads = result["reads"].as_object().ok_or("沒有讀回結果")?;
    ensure!(reads.len() == 4, "應該有 4 種讀法，只有 {}", reads.len());
    for (name, read) in reads {
        let read: Vec<u8> = serde_json::from_value(read.clone())?;
        let different = read.chunks(4).zip(expected.chunks(4)).filter(|(a, b)| a != b).count();
        ensure!(read.len() == expected.len() && different == 0, "{name}：{different} 個像素不同");
    }
    ensure!(page.errors.is_empty(), "主控台有錯誤：{:?}", page.errors);

    // 沒有的檔案和 assets/ 以外的檔案都要是 404；瀏覽器也會記一筆錯誤，順便確認上面的檢查真的抓得到。
    for path in ["assets/minecraft/none.png", "version.json", "assets/../version.json"] {
        let status = page.eval(&format!("fetch({}).then((r) => r.status)", json!(url(path))))?;
        ensure!(status == 404, "{path} 回傳 {status}，應該是 404");
    }
    page.eval("new Promise((done) => setTimeout(done, 200))")?;
    ensure!(!page.errors.is_empty(), "404 沒有出現在主控台，錯誤檢查沒有作用");
    Ok(format!(
        "{}×{} 共 {} 個像素（透明度 0～255），4 種讀法全部相同，主控台 0 個錯誤；{}",
        fake::SIZE.0,
        fake::SIZE.1,
        expected.len() / 4,
        result["renderer"].as_str().unwrap_or_default()
    ))
}

type Client = RunningService<RoleClient, ()>;

/// 啟動 `anvilkit.exe mcp <哪一個>`，用 MCP 用戶端連上後執行 `run`。
fn with_client(
    sandbox: &Sandbox,
    exe: &Path,
    which: &str,
    run: impl AsyncFnOnce(Client, tokio::process::Child) -> Outcome,
) -> Outcome {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let mut command: tokio::process::Command = sandbox.command(exe).into();
        command.args(["mcp", which]).stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true);
        let mut child = command.spawn()?;
        let pipes = (child.stdout.take().ok_or("沒有 stdout")?, child.stdin.take().ok_or("沒有 stdin")?);
        let client = tokio::time::timeout(Duration::from_secs(20), ().serve(pipes)).await??;
        run(client, child).await
    })
}

async fn call(client: &Client, tool: &'static str, arguments: Value) -> Result<CallToolResult> {
    let mut request = CallToolRequestParams::new(tool);
    request.arguments = arguments.as_object().cloned();
    Ok(client.call_tool(request).await?)
}

fn text_of(result: &CallToolResult) -> String {
    let content = serde_json::to_value(&result.content).unwrap_or_default();
    content[0]["text"].as_str().unwrap_or_default().to_owned()
}

fn forward(exe: &Path) -> Outcome {
    let sandbox = Sandbox::new()?;
    fake::install(&sandbox.home(), "forward")?;
    with_client(&sandbox, exe, "map", async |client, mut child| {
        let names: Vec<_> = client.list_all_tools().await?.into_iter().map(|t| t.name).collect();
        ensure!(names == ["component_info", "echo"], "工具清單不是子程序的：{names:?}");

        let info = call(&client, "component_info", json!({})).await?.structured_content.unwrap_or_default();
        ensure!(info["version"] == format!("{}+forward", LOCK.version) && info["mode"] == "agent", "回覆不對：{info}");
        let pid = info["pid"].as_u64().ok_or("沒有 pid")? as u32;

        let echoed = call(&client, "echo", json!({"text": SAMPLE})).await?;
        ensure!(echoed.structured_content == Some(json!({"text": SAMPLE})), "文字被改到了：{echoed:?}");
        let refused = call(&client, "echo", json!({})).await?;
        ensure!(refused.is_error == Some(true) && text_of(&refused).contains("缺少 text"), "錯誤沒有原樣送回");
        ensure!(is_running(pid), "子程序提早結束了");

        // 關閉 stdin，兩個程序都要自己結束。
        client.cancel().await?;
        let status = tokio::time::timeout(EXIT_LIMIT, child.wait()).await.map_err(|_| "主程式 10 秒內沒有結束")??;
        ensure!(status.success(), "主程式的結束代碼是 {status}");
        wait_until(EXIT_LIMIT, || !is_running(pid)).ok_or("子程序 10 秒內沒有結束")?;
        Ok("工具清單、結果、錯誤、中文與 emoji 都正確；關閉 stdin 後兩個程序都自行結束".into())
    })
}

fn not_installed(exe: &Path) -> Outcome {
    let sandbox = Sandbox::new()?;
    with_client(&sandbox, exe, "map", async |client, _child| {
        let tools = client.list_all_tools().await?;
        ensure!(tools.len() == 5, "應該列出 5 個工具，只有 {}", tools.len());
        let reply = call(&client, "progress", json!({})).await?;
        ensure!(reply.is_error == Some(true) && text_of(&reply).contains(NOT_INSTALLED), "回覆不對：{reply:?}");

        // 使用者這時安裝好元件，不必重新連線就能用。
        fake::install(&sandbox.home(), "later")?;
        let info = call(&client, "component_info", json!({})).await?.structured_content.unwrap_or_default();
        ensure!(info["version"] == format!("{}+later", LOCK.version), "安裝後仍不能用：{info}");
        client.cancel().await?;
        Ok(format!("「{}」；安裝後同一個連線就能用", text_of(&reply)))
    })
}

fn killed(exe: &Path) -> Outcome {
    let sandbox = Sandbox::new()?;
    fake::install(&sandbox.home(), "killed")?;
    with_client(&sandbox, exe, "map", async |client, mut child| {
        let info = call(&client, "component_info", json!({})).await?.structured_content.unwrap_or_default();
        let pid = info["pid"].as_u64().ok_or("沒有 pid")? as u32;
        child.kill().await?;
        let took = wait_until(EXIT_LIMIT, || !is_running(pid)).ok_or("子程序 10 秒內沒有結束")?;
        Ok(format!("{took:.0?} 內結束"))
    })
}

fn items(exe: &Path) -> Outcome {
    let sandbox = Sandbox::new()?;
    with_client(&sandbox, exe, "items", async |client, _child| {
        let name = client.peer_info().and_then(|i| i.server_info.as_ref().map(|s| s.name.clone()));
        ensure!(name.as_deref() == Some("anvilkit-items"), "伺服器名稱不對：{name:?}");
        client.cancel().await?;
        Ok("連線成功".into())
    })
}

/// 用真正的 Agent 呼叫一次。暗號只存在子程序裡，答得出來就代表真的轉送過去又回來。
fn claude(exe: &Path) -> Outcome {
    let sandbox = Sandbox::new()?;
    let secret = format!("{:08x}", std::process::id().wrapping_mul(0x9e37_79b1));
    fake::install(&sandbox.home(), &secret)?;
    let environment: serde_json::Map<_, _> =
        sandbox.environment().into_iter().map(|(k, v)| (k.into(), json!(v))).collect();
    let config = json!({"mcpServers": {"anvilkit-map": {
        "type": "stdio", "command": exe, "args": ["mcp", "map"], "env": environment,
    }}});
    let config_file = sandbox.dir.path().join("mcp.json");
    fs::write(&config_file, config.to_string())?;
    let output = Command::new("claude")
        .args(["-p", "呼叫 component_info 工具一次，然後只回覆它的 version 欄位，不要加其他文字。"])
        .args(["--model", "haiku", "--max-turns", "4", "--output-format", "json", "--strict-mcp-config"])
        .args(["--allowedTools", "mcp__anvilkit-map__component_info", "--mcp-config"])
        .arg(&config_file)
        .current_dir(sandbox.dir.path())
        .stdin(Stdio::null())
        .output()?;
    let reply: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("claude 沒有回傳 JSON（{e}）：{}", String::from_utf8_lossy(&output.stderr)))?;
    let answer = reply["result"].as_str().unwrap_or_default();
    ensure!(reply["is_error"] == false && answer.contains(&secret), "回覆裡沒有暗號 {secret}：{reply}");
    Ok(format!("回覆「{}」，{} 回合", answer.trim(), reply["num_turns"]))
}
