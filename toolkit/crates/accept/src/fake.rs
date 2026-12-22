//! 驗收用的假環境：自製的遊戲資料夾、假的地圖翻譯元件。全部是自編內容。

use std::error::Error;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anvilkit_component::{Home, LOCK};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, JsonObject, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData, ServerHandler, ServiceExt};
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub const GAME_VERSION: &str = "98.2";
pub const TEXTURE: &str = "assets/minecraft/textures/item/accept.png";
pub const SIZE: (u32, u32) = (32, 16);

/// 測試圖的 RGBA 像素：雜亂的顏色，透明度從 0 到 255 都有。
pub fn pixels() -> Vec<u8> {
    let mut state = 0x2545_f491_u32;
    (0..SIZE.0 * SIZE.1 * 4)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 11) as u8
        })
        .collect()
}

/// 建立遊戲資料夾，jar 裡只有一張自製的圖。
pub fn game(root: &Path) -> Result<()> {
    let dir = root.join("versions").join(GAME_VERSION);
    fs::create_dir_all(&dir)?;
    let info = json!({"id": GAME_VERSION, "type": "release", "releaseTime": "2030-01-01T00:00:00+00:00"});
    fs::write(dir.join(format!("{GAME_VERSION}.json")), info.to_string())?;

    let mut image = Vec::new();
    let mut encoder = png::Encoder::new(&mut image, SIZE.0, SIZE.1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&pixels())?;

    let mut jar = zip::ZipWriter::new(File::create(dir.join(format!("{GAME_VERSION}.jar")))?);
    for (name, bytes) in [(TEXTURE, image.as_slice()), ("version.json", b"{}")] {
        jar.start_file(name, SimpleFileOptions::default())?;
        jar.write_all(bytes)?;
    }
    jar.finish()?;
    Ok(())
}

/// 把自己複製成元件，照介面規格第 4 節安裝到 `home`。`secret` 是回覆裡要帶的暗號。
pub fn install(home: &Home, secret: &str) -> Result<PathBuf> {
    let dir = home.component(&LOCK);
    fs::create_dir_all(&dir)?;
    let entry = "anvill10n-component.exe";
    fs::copy(std::env::current_exe()?, dir.join(entry))?;
    fs::write(dir.join("secret.txt"), secret)?;
    let manifest = json!({
        "name": LOCK.name, "version": LOCK.version, "protocol": LOCK.protocol, "entry": entry,
        // 假元件不測雜湊核對，那是 J1 的項目。
        "files": {entry: ""},
    });
    fs::write(dir.join("component.json"), manifest.to_string())?;
    Ok(dir)
}

/// 假元件的本體。
struct Component {
    mode: String,
    secret: String,
}

impl ServerHandler for Component {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("anvill10n", LOCK.version.clone()))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<ListToolsResult, ErrorData> {
        let schema = |value: Value| -> JsonObject { value.as_object().cloned().unwrap_or_default() };
        Ok(ListToolsResult::with_all_items(vec![
            Tool::new("component_info", "地圖翻譯的版本與模式", schema(json!({"type": "object"}))),
            Tool::new(
                "echo",
                "原樣送回文字",
                schema(json!({"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]})),
            ),
        ]))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<CallToolResponse, ErrorData> {
        let result = match request.name.as_ref() {
            "component_info" => CallToolResult::structured(json!({
                "name": LOCK.name, "version": format!("{}+{}", LOCK.version, self.secret),
                "protocol": LOCK.protocol, "mode": self.mode, "pid": std::process::id(),
            })),
            "echo" => match request.arguments.as_ref().and_then(|a| a.get("text")) {
                Some(text) => CallToolResult::structured(json!({"text": text})),
                None => CallToolResult::error(vec![ContentBlock::text("缺少 text，請補上再試。")]),
            },
            name => return Err(ErrorData::invalid_params(format!("沒有工具 {name}"), None)),
        };
        Ok(result.into())
    }
}

/// `anvill10n-component.exe serve --mode <模式> --workspaces <資料夾>`。
pub fn serve(args: &[String]) -> ExitCode {
    let mode = match args {
        [_, flag, mode, workspaces, _] if flag == "--mode" && workspaces == "--workspaces" => mode.clone(),
        _ => {
            eprintln!("參數不符合介面規格第 2 節：{args:?}");
            return ExitCode::from(2);
        }
    };
    let secret = std::env::current_exe()
        .and_then(|exe| fs::read_to_string(exe.with_file_name("secret.txt")))
        .unwrap_or_default();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("建立 runtime");
    let result = runtime.block_on(async {
        let service = Component { mode, secret }.serve(rmcp::transport::stdio()).await?;
        service.waiting().await?;
        Ok::<_, Box<dyn Error>>(())
    });
    runtime.shutdown_background();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("假元件停止了：{e}");
            ExitCode::FAILURE
        }
    }
}
