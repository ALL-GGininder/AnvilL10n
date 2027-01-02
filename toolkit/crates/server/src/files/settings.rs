//! 伺服器設定（計畫 6.5）：欄位表、讀寫 `server.properties`、伺服器圖示。
//!
//! 欄位表 `data/properties.json` 的說明是自己寫的；每個版本有哪些欄位、預設值是什麼，
//! 用官方程式產生的檔案核對（`tests/official-properties.json`）。

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::SystemTime;

use anvilkit_core::data::VERSIONS;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::console::Core;
use crate::folder::{Config, Folder, Servers, is_settled, read_json, write_file, write_json};
use crate::properties::Properties;

/// 一個值最長多少字。
const LONGEST: usize = 10_000;
/// 圖示一定要是 64×64。
pub const ICON: u32 = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Bool,
    Number,
    Choice,
    Text,
    /// 密碼：不送到畫面，也不寫進記錄、事件和備份。
    Secret,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub key: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    /// 清單以外的值也可以，例如資料包加的世界類型。
    #[serde(default)]
    pub open: bool,
    /// 每個世界各自一份。
    #[serde(default)]
    pub world: bool,
    /// 改之前要先說明。
    #[serde(default)]
    pub danger: bool,
    /// 不能和別的連接埠相同。
    #[serde(default)]
    pub port: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub title: String,
    pub fields: Vec<Field>,
}

static TABLE: LazyLock<Vec<Group>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../data/properties.json")).unwrap_or_default());

fn place(version: &str) -> Option<usize> {
    VERSIONS.iter().position(|known| known.version == version)
}

/// 這個版本有的欄位。
pub fn table(version: &str) -> Vec<Group> {
    let at = place(version);
    let has = |field: &Field| {
        let after = field.since.as_deref().is_none_or(|since| at >= place(since));
        after && field.until.as_deref().is_none_or(|until| at <= place(until))
    };
    TABLE
        .iter()
        .map(|group| Group { title: group.title.clone(), fields: group.fields.iter().filter(|field| has(field)).cloned().collect() })
        .filter(|group| !group.fields.is_empty())
        .collect()
}

fn find(key: &str) -> Option<&'static Field> {
    TABLE.iter().flat_map(|group| &group.fields).find(|field| field.key == key)
}

/// 每個世界各自一份的欄位。
pub fn world_keys() -> impl Iterator<Item = &'static str> {
    TABLE.iter().flat_map(|group| &group.fields).filter(|field| field.world).map(|field| field.key.as_str())
}

pub fn is_secret(key: &str) -> bool {
    // 不認得的欄位看名稱：寧可多遮。
    find(key).map_or_else(
        || ["password", "secret", "token"].iter().any(|word| key.to_lowercase().contains(word)),
        |field| field.kind == Kind::Secret,
    )
}

/// 畫面要的全部內容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct View {
    pub groups: Vec<Group>,
    /// 密碼不在裡面。
    pub values: BTreeMap<String, String>,
    /// 已經有設定的密碼。
    pub secrets: Vec<String>,
    /// 表裡沒有的欄位。
    pub others: Vec<String>,
    /// 這次讀到的檔案；存檔時要還給我們，才知道有沒有在外面被改過。
    pub stamp: String,
    /// 執行中的伺服器正在用的值；和 `values` 不同的要重新啟動才生效。
    pub running: BTreeMap<String, String>,
}

fn file(folder: &Folder, config: &Config) -> PathBuf {
    folder.files(config).join("server.properties")
}

/// 設定檔的內容。伺服器的資料夾在、只是還沒有這個檔案時是空的（匯入之後還沒有啟動過）；
/// 遊戲啟動時會補上其他的。資料夾不在是錯誤，否則存檔會在錯的位置建立一個。
pub(crate) fn load(folder: &Folder, config: &Config) -> io::Result<Vec<u8>> {
    match fs::read(file(folder, config)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound && folder.files(config).is_dir() => Ok(vec![]),
        read => read,
    }
}

fn stamp(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().take(16).map(|b| format!("{b:02x}")).collect()
}

fn plain(properties: &Properties) -> BTreeMap<String, String> {
    properties.all().into_iter().filter(|(key, _)| !is_secret(key)).collect()
}

fn running_file(folder: &Folder) -> PathBuf {
    folder.path().join("running.json")
}

/// 伺服器啟動時記下正在用的值，不含密碼。
pub fn remember(folder: &Folder, config: &Config) -> io::Result<()> {
    let properties = Properties::parse(&fs::read(file(folder, config))?);
    write_json(&running_file(folder), &plain(&properties))
}

/// 執行中的伺服器正在用的值，不含密碼；和檔案裡的不同時，重新啟動才會換。
pub fn running(folder: &Folder) -> BTreeMap<String, String> {
    read_json(&running_file(folder)).ok().flatten().unwrap_or_default()
}

/// 伺服器現在用的值，不含密碼。執行中的（`alive`）不會重讀檔案，改好的要重新啟動才生效。
pub fn in_use(folder: &Folder, config: &Config, alive: bool) -> BTreeMap<String, String> {
    let kept = if alive { running(folder) } else { BTreeMap::new() };
    // 沒有記下來的話（那時寫不進去），檔案裡的最接近。
    if kept.is_empty() { plain(&Properties::parse(&load(folder, config).unwrap_or_default())) } else { kept }
}

/// 白名單有沒有打開。還沒有這一欄時（第一次啟動之前）是遊戲的預設：26.3 起是打開的。
pub fn whitelist(values: &BTreeMap<String, String>, version: &str) -> bool {
    values.get("white-list").map_or_else(|| place(version) >= place("26.3"), |value| value == "true")
}

/// 改寫 `server.properties`，傳回檔案現在的內容；沒有改變時不寫。
/// 視窗和保管程序是不同的程序，一次只讓一個改，才不會蓋掉對方剛改的。
fn rewrite<E>(
    folder: &Folder, config: &Config, failed: impl Fn(io::Error) -> E,
    action: impl FnOnce(&[u8], &mut Properties) -> Result<(), E>,
) -> Result<Vec<u8>, E> {
    let _turn = folder.turn("settings.lock").map_err(&failed)?;
    let path = file(folder, config);
    let bytes = load(folder, config).map_err(&failed)?;
    let before = Properties::parse(&bytes);
    let mut after = before.clone();
    action(&bytes, &mut after)?;
    if after == before {
        return Ok(bytes);
    }
    let bytes = after.to_bytes();
    write_file(&path, &bytes).map_err(failed)?;
    Ok(bytes)
}

/// 只改一項。
pub fn set(folder: &Folder, config: &Config, key: &str, value: &str) -> io::Result<()> {
    rewrite(folder, config, |e| e, |_, properties| {
        properties.set(key, value);
        Ok(())
    })
    .map(drop)
}

/// 保管程序記著的設定，含密碼，只留在記憶體裡。
///
/// 遊戲改其中一項時（白名單的開關、`/setidletimeout`、外掛改的），會把它記憶體裡的整份寫回去，
/// 執行中存好的設定就變回舊的。所以記下兩邊的，被蓋掉時放回去。
#[derive(Debug, Default)]
pub struct Kept {
    /// 檔案最後的內容，和什麼時候改的。
    seen: Vec<u8>,
    at: Option<SystemTime>,
    /// 遊戲正在用的。
    game: BTreeMap<String, String>,
}

/// 遊戲每次寫檔都把時間寫在開頭的註解，別人存檔時不會改。
fn written(bytes: &[u8]) -> Vec<&[u8]> {
    bytes.split(|b| *b == b'\n').take_while(|line| line.starts_with(b"#")).collect()
}

impl Kept {
    /// 要啟動了：遊戲會讀到現在的內容。
    pub fn start(folder: &Folder, config: &Config) -> Self {
        let seen = fs::read(file(folder, config)).unwrap_or_default();
        Self { game: Properties::parse(&seen).all(), seen, at: None }
    }

    /// 檔案改過的話看一次，把遊戲蓋掉的放回去。`by_game` 是主控台說遊戲剛改了設定。
    /// 錯誤是現在讀不到（別的程式正在使用），要再看一次。
    pub fn look(&mut self, folder: &Folder, config: &Config, by_game: bool) -> io::Result<()> {
        let at = fs::metadata(file(folder, config))?.modified()?;
        if self.at == Some(at) {
            return Ok(());
        }
        let mut used = None;
        self.seen = rewrite(folder, config, |e| e, |bytes, properties| {
            // 遊戲寫檔時先清空、再寫入，剛好在中間：不能當成設定都清掉了。
            if bytes.is_empty() && !self.seen.is_empty() {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let time = written(bytes);
            if bytes != self.seen && (by_game || (time.len() > 1 && time != written(&self.seen))) {
                let now = properties.all();
                for (key, value) in Properties::parse(&self.seen).all() {
                    // 和它原本用的不同，就是它這次要改的。
                    if now.get(&key) != Some(&value) && now.get(&key) == self.game.get(&key) {
                        properties.set(&key, &value);
                    }
                }
                used = Some(now);
            }
            Ok(())
        })?;
        // 寫好了才記：寫不進去的下次再試時，還要分得出哪一項是遊戲這次改的。
        if let Some(used) = used {
            self.game = used;
            self.remember(folder);
        }
        self.at = is_settled(at).then_some(at);
        Ok(())
    }

    /// 遊戲現在有沒有用白名單。
    pub fn whitelist(&self) -> Option<bool> {
        self.game.get("white-list").map(|value| value == "true")
    }

    /// 使用者打開（或關閉）了白名單。本來就是這樣時遊戲不會寫檔，所以檔案裡的也換成一樣的，
    /// 否則下次啟動會變回去。
    pub fn gate(&mut self, folder: &Folder, config: &Config, on: bool) -> io::Result<()> {
        let value = if on { "true" } else { "false" };
        self.game.insert("white-list".into(), value.into());
        self.remember(folder);
        set(folder, config, "white-list", value)
    }

    fn remember(&self, folder: &Folder) {
        let game: BTreeMap<_, _> = self.game.iter().filter(|(key, _)| !is_secret(key)).collect();
        let _ = write_json(&running_file(folder), &game);
    }
}

pub fn view(folder: &Folder, config: &Config) -> io::Result<View> {
    let bytes = load(folder, config)?;
    let properties = Properties::parse(&bytes);
    let groups = table(&config.version);
    let known = |key: &str| key == "level-name" || groups.iter().any(|group| group.fields.iter().any(|field| field.key == key));
    let all = properties.all();
    Ok(View {
        secrets: all.iter().filter(|(key, value)| is_secret(key) && !value.is_empty()).map(|(key, _)| key.clone()).collect(),
        others: all.keys().filter(|key| !known(key)).cloned().collect(),
        values: plain(&properties),
        groups,
        stamp: stamp(&bytes),
        running: running(folder),
    })
}

/// 沒有存檔的原因。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Refused {
    /// 檔案在外面被改過。
    Changed,
    /// 這幾欄要改；鍵是欄位。
    Fields { fields: BTreeMap<String, String> },
    Failed { message: String },
}

fn check(field: Option<&Field>, value: &str) -> Result<(), String> {
    if value.chars().count() > LONGEST {
        return Err("太長了".into());
    }
    let Some(field) = field else { return Ok(()) };
    match field.kind {
        Kind::Bool if !["true", "false"].contains(&value) => Err("只能是 true 或 false".into()),
        Kind::Number => match value.trim().parse::<i64>() {
            Err(_) => Err("請填整數".into()),
            Ok(number) if field.min.is_some_and(|min| number < min) => Err(format!("最小是 {}", field.min.unwrap_or_default())),
            Ok(number) if field.max.is_some_and(|max| number > max) => Err(format!("最大是 {}", field.max.unwrap_or_default())),
            Ok(_) => Ok(()),
        },
        // 遊戲一讀設定檔就解析它，寫錯的話整個伺服器都開不起來。
        Kind::Text if field.key == "generator-settings" && !value.is_empty() && serde_json::from_str::<serde_json::Map<_, _>>(value).is_err() => {
            Err("不是正確的 JSON，存了伺服器會開不起來".into())
        }
        Kind::Choice if !field.open && !field.choices.iter().any(|choice| choice.value == value) => Err("不在可以選的項目裡".into()),
        _ => Ok(()),
    }
}

/// 只寫入有改變的欄位。`stamp` 是 [`view`] 給的；`None` 是使用者決定不管外面的修改。
pub fn save(
    servers: &Servers, folder: &Folder, config: &Config, changes: &BTreeMap<String, String>, seen: Option<&str>,
) -> Result<(), Refused> {
    let failed = |e: io::Error| Refused::Failed { message: format!("沒有存檔（{e}）。") };
    rewrite(folder, config, failed, |bytes, properties| {
        if seen.is_some_and(|seen| seen != stamp(bytes)) {
            return Err(Refused::Changed);
        }
        let mut wrong = BTreeMap::new();
        for (key, value) in changes {
            // 切換世界有自己的做法，見 `worlds.rs`。
            let reason = if key == "level-name" || key.trim().is_empty() { Err("不能在這裡改".into()) } else { check(find(key), value) };
            if let Err(reason) = reason {
                wrong.insert(key.clone(), reason);
            }
            // 遊戲讀不懂前後有空白的數字，會改用預設值。
            let number = find(key).is_some_and(|field| matches!(field.kind, Kind::Number));
            properties.set(key, if number { value.trim() } else { value });
        }
        ports(servers, folder, properties, changes, &mut wrong);
        // 打開管理協定時，密碼一定要剛好這樣，否則伺服器開不起來；空的遊戲會自己產生。
        let secret = properties.get("management-server-secret").unwrap_or_default();
        let fine = secret.is_empty() || (secret.len() == 40 && secret.bytes().all(|b| b.is_ascii_alphanumeric()));
        let touched = ["management-server-enabled", "management-server-secret"].iter().any(|key| changes.contains_key(*key));
        if touched && !fine && properties.get("management-server-enabled") == Some("true") {
            wrong.insert("management-server-secret".into(), "要剛好 40 個英文字母或數字".into());
        }
        if wrong.is_empty() { Ok(()) } else { Err(Refused::Fields { fields: wrong }) }
    })?;
    if let Some(difficulty) = changes.get("difficulty").filter(|_| config.core == Core::Paper) {
        let world = crate::keeper::world(folder, config);
        crate::players::set_pending_difficulty(folder, Some((world, difficulty.clone()))).map_err(failed)?;
    }
    Ok(())
}

/// 同一個伺服器裡正在使用的連接埠不能相同；也不能和別的伺服器相同。
fn ports(
    servers: &Servers, folder: &Folder, properties: &Properties, changes: &BTreeMap<String, String>,
    wrong: &mut BTreeMap<String, String>,
) {
    let read = |properties: &Properties, key: &str| properties.get(key).and_then(|text| text.trim().parse::<u16>().ok());
    let on = |properties: &Properties, key: &str| properties.get(key) == Some("true");
    let main = read(properties, "server-port");
    // 查詢用的是 UDP，可以和主要的連接埠相同。
    if on(properties, "enable-rcon") && main.is_some() && main == read(properties, "rcon.port") {
        wrong.entry("rcon.port".into()).or_insert("和伺服器的連接埠相同".into());
    }
    if !changes.contains_key("server-port") {
        return;
    }
    for other in servers.list().into_iter().filter(|other| other.id != folder.id) {
        let Ok(config) = other.config() else { continue };
        let theirs = Properties::parse(&fs::read(file(&other, &config)).unwrap_or_default());
        if main.is_some() && main == Some(crate::check::port(theirs.get("server-port"))) {
            wrong.entry("server-port".into()).or_insert(format!("「{}」已經用了這個連接埠", config.name));
        }
    }
}

/// 圖示。畫面已經縮成 64×64 的 PNG，這裡只核對。
pub fn set_icon(folder: &Folder, config: &Config, png: &[u8]) -> io::Result<()> {
    let bad = |reason: &str| Err(io::Error::new(io::ErrorKind::InvalidData, reason));
    // 開頭 8 個位元組是 PNG 的記號，接著是 IHDR，寬和高在第 16、20 個位元組。
    if png.len() < 33 || !png.starts_with(b"\x89PNG\r\n\x1a\n") || &png[12..16] != b"IHDR" {
        return bad("不是 PNG");
    }
    let number = |at: usize| u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]);
    if (number(16), number(20)) != (ICON, ICON) || png.len() > 1 << 20 {
        return bad("圖示要是 64×64");
    }
    write_file(&folder.files(config).join("server-icon.png"), png)
}

#[cfg(test)]
mod tests {
    use anvilkit_component::Home;

    use super::*;

    /// P6-U2 第 3 條：和官方程式產生的逐項相符，沒有少、沒有多，預設值也合法。
    #[test]
    fn the_table_matches_the_official_files() {
        #[derive(Deserialize)]
        struct Official {
            all: BTreeMap<String, String>,
            versions: BTreeMap<String, BTreeMap<String, String>>,
        }
        let official: Official = serde_json::from_str(include_str!("../../tests/official-properties.json")).unwrap();
        assert_eq!(official.versions.len(), VERSIONS.len());
        for known in &VERSIONS {
            let own = &official.versions[known.version];
            let mut keys: Vec<&String> = official.all.keys().chain(own.keys()).filter(|key| *key != "level-name").collect();
            keys.sort();
            let table = table(known.version);
            let mut ours: Vec<&String> = table.iter().flat_map(|group| &group.fields).map(|field| &field.key).collect();
            ours.sort();
            assert_eq!(ours, keys, "{}", known.version);
            for (key, value) in official.all.iter().chain(own) {
                assert_eq!(check(find(key), value), Ok(()), "{} {key}={value}", known.version);
            }
            assert_eq!(whitelist(&BTreeMap::new(), known.version), own["white-list"] == "true", "{} 的預設", known.version);
        }
        assert!(TABLE.iter().flat_map(|group| &group.fields).all(|field| !field.name.is_empty()));
    }

    fn setup() -> (tempfile::TempDir, Servers, Folder, Config) {
        let dir = tempfile::tempdir().unwrap();
        let servers = Servers::new(&Home::at(dir.path()));
        let folder = servers.folder("a").unwrap();
        let config = Config::new("甲", "1.21.11");
        folder.save(&config).unwrap();
        write_file(&file(&folder, &config), "#說明\nmotd=舊的\nserver-port=25565\nrcon.password=秘密abc\nmy-key=1\nlevel-name=world\nenable-rcon=true\nrcon.port=25575\n".as_bytes()).unwrap();
        (dir, servers, folder, config)
    }

    fn changes(all: &[(&str, &str)]) -> BTreeMap<String, String> {
        all.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect()
    }

    /// 第 1、6、8 條。
    #[test]
    fn only_changes_are_written_and_secrets_stay_hidden() {
        let (_dir, servers, folder, config) = setup();
        let seen = view(&folder, &config).unwrap();
        assert_eq!((seen.others.clone(), seen.secrets.clone()), (vec!["my-key".to_owned()], vec!["rcon.password".to_owned()]));
        assert!(!serde_json::to_string(&seen).unwrap().contains("秘密abc"));
        remember(&folder, &config).unwrap();
        assert!(!fs::read_to_string(folder.path().join("running.json")).unwrap().contains("秘密abc"));
        save(&servers, &folder, &config, &changes(&[("motd", "新的 😀"), ("my-key", "2")]), Some(&seen.stamp)).unwrap();
        let text = fs::read_to_string(file(&folder, &config)).unwrap();
        assert_eq!(text, "#說明\nmotd=新的 😀\nserver-port=25565\nrcon.password=秘密abc\nmy-key=2\nlevel-name=world\nenable-rcon=true\nrcon.port=25575\n");
        // 上面存過之後，原本看到的已經是舊的。
        assert_eq!(save(&servers, &folder, &config, &changes(&[("motd", "x")]), Some(&seen.stamp)), Err(Refused::Changed));
        assert_eq!(fs::read_to_string(file(&folder, &config)).unwrap(), text);
        save(&servers, &folder, &config, &changes(&[("motd", "x")]), None).unwrap();
        let now = view(&folder, &config).unwrap();
        assert_eq!((now.values["motd"].as_str(), now.running["motd"].as_str()), ("x", "舊的"));
    }

    /// 遊戲把記憶體裡的整份寫回去時，只留下它這次改的那一項；看得出是誰寫的，不必等主控台的句子。
    #[test]
    fn what_the_game_overwrites_is_put_back() {
        let (_dir, servers, folder, config) = setup();
        let path = file(&folder, &config);
        let game = |time: u32, motd: &str, idle: &str| {
            let text = format!("#Minecraft server properties\r\n#Sun Dec 27 0{time}:00:00 CST 2026\r\nmotd={motd}\r\nplayer-idle-timeout={idle}\r\nrcon.password=秘密abc\r\n");
            fs::write(&path, text).unwrap();
        };
        let now = || Properties::parse(&fs::read(&path).unwrap()).all();
        let user = |changed: &[(&str, &str)]| save(&servers, &folder, &config, &changes(changed), None).unwrap();
        game(0, "舊的", "0");
        let mut kept = Kept::start(&folder, &config);
        let mut look = || kept.look(&folder, &config, false).unwrap();
        // 啟動完會寫一次，內容相同。
        game(1, "舊的", "0");
        look();
        user(&[("motd", "新的"), ("rcon.password", "換過的")]);
        look();
        game(2, "舊的", "30");
        look();
        assert_eq!([&now()["motd"], &now()["player-idle-timeout"], &now()["rcon.password"]], ["新的", "30", "換過的"]);
        assert_eq!([&running(&folder)["motd"], &running(&folder)["player-idle-timeout"]], ["舊的", "30"]);
        assert!(!fs::read_to_string(running_file(&folder)).unwrap().contains("秘密abc"));
        // 使用者自己改回原來的，不是被蓋掉。
        user(&[("motd", "舊的")]);
        look();
        assert_eq!(now()["motd"], "舊的");
        game(3, "外掛改的", "30");
        look();
        assert_eq!([&now()["motd"], &now()["rcon.password"]], ["外掛改的", "換過的"]);
        // 只是看的話，一個位元組都不動。
        fs::write(&path, b"motd=caf\xe9\n").unwrap();
        look();
        assert_eq!(fs::read(&path).unwrap(), b"motd=caf\xe9\n");
    }

    /// 遊戲寫的設定檔，和使用者存過的設定。
    fn overwritten() -> (tempfile::TempDir, Folder, Config, Kept) {
        let (dir, servers, folder, config) = setup();
        by_game(&folder, &config, 0, "false");
        let mut kept = Kept::start(&folder, &config);
        save(&servers, &folder, &config, &changes(&[("motd", "新的")]), None).unwrap();
        kept.look(&folder, &config, false).unwrap();
        by_game(&folder, &config, 1, "true");
        (dir, folder, config, kept)
    }

    fn by_game(folder: &Folder, config: &Config, time: u32, gate: &str) {
        let text = format!("#Minecraft server properties\n#Sun Dec 27 0{time}:00:00 CST 2026\nmotd=舊的\nwhite-list={gate}\n");
        fs::write(file(folder, config), text).unwrap();
    }

    /// Windows 的修改時間大約 16 毫秒才跳一次：剛看過、遊戲馬上又寫一次時，時間可能完全相同。
    #[test]
    fn two_changes_at_the_same_time_are_both_seen() {
        let (_dir, folder, config, mut kept) = overwritten();
        let path = file(&folder, &config);
        // 第二次看的是自己剛放回去的。
        kept.look(&folder, &config, false).unwrap();
        kept.look(&folder, &config, false).unwrap();
        let at = fs::metadata(&path).unwrap().modified().unwrap();
        by_game(&folder, &config, 2, "false");
        fs::File::options().write(true).open(&path).unwrap().set_modified(at).unwrap();
        kept.look(&folder, &config, false).unwrap();
        let now = Properties::parse(&fs::read(&path).unwrap()).all();
        assert_eq!([&now["motd"], &now["white-list"]], ["新的", "false"]);
    }

    /// 放回去的時候寫不進去（例如防毒軟體占著），下次再試：遊戲剛改的那一項不能也變回舊的。
    #[test]
    fn a_failed_write_is_tried_again_without_losing_the_change() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_dir, folder, config, mut kept) = overwritten();
        let path = file(&folder, &config);
        let share_read_and_write = 3;
        let held = fs::File::options().read(true).share_mode(share_read_and_write).open(&path).unwrap();
        assert!(kept.look(&folder, &config, false).is_err());
        drop(held);
        kept.look(&folder, &config, false).unwrap();
        let now = Properties::parse(&fs::read(&path).unwrap()).all();
        assert_eq!([&now["motd"], &now["white-list"]], ["新的", "true"]);
    }

    /// 匯入之後還沒有啟動過的：記憶體和 Java 也在這一頁，要打得開，也要能先設好。
    #[test]
    fn a_server_without_settings_can_be_set_up_first() {
        let (_dir, servers, folder, config) = setup();
        fs::remove_file(file(&folder, &config)).unwrap();
        let seen = view(&folder, &config).unwrap();
        assert!(seen.values.is_empty());
        save(&servers, &folder, &config, &changes(&[("motd", "先設好")]), Some(&seen.stamp)).unwrap();
        assert_eq!(view(&folder, &config).unwrap().values["motd"], "先設好");
        // 整個資料夾不在（例如隨身碟沒有接上）時不能自己建立一個。
        fs::remove_dir_all(folder.files(&config)).unwrap();
        assert!(view(&folder, &config).is_err());
        assert!(save(&servers, &folder, &config, &changes(&[("motd", "x")]), None).is_err());
        assert!(!folder.files(&config).exists());
    }

    /// 第 5 條。
    #[test]
    fn wrong_values_name_the_field() {
        let (_dir, servers, folder, config) = setup();
        let other = servers.folder("b").unwrap();
        other.save(&Config::new("乙", "1.21.11")).unwrap();
        write_file(&file(&other, &Config::new("乙", "1.21.11")), b"server-port=25570\n").unwrap();
        let before = fs::read(file(&folder, &config)).unwrap();
        let refused = |all: &[(&str, &str)]| match save(&servers, &folder, &config, &changes(all), None) {
            Err(Refused::Fields { fields }) => fields,
            other => panic!("{other:?}"),
        };
        for (key, value) in [
            ("max-players", "-1"), ("max-players", "x"), ("max-players", ""), ("max-players", "1.5"), ("view-distance", "33"),
            ("pvp", "yes"), ("difficulty", "5"), ("level-name", "x"), ("server-port", "0"), ("server-port", "25570"),
            ("rcon.port", "25565"), ("motd", &"長".repeat(10_001)),
        ] {
            assert_eq!(refused(&[(key, value)]).keys().collect::<Vec<_>>(), [key], "{key}={value}");
        }
        assert_eq!(refused(&[("max-players", "x"), ("pvp", "x")]).len(), 2);
        assert_eq!(fs::read(file(&folder, &config)).unwrap(), before);
        save(&servers, &folder, &config, &changes(&[("level-type", "mymod:strange"), ("max-players", "30")]), None).unwrap();
    }

    /// 遊戲在讀設定檔時就會當掉的，存檔時先說。
    #[test]
    fn settings_that_stop_the_server_are_refused() {
        let (_dir, servers, folder, config) = setup();
        let save = |all: &[(&str, &str)]| save(&servers, &folder, &config, &changes(all), None);
        for good in ["", "{}", r#"{"layers":[{"block":"minecraft:stone","height":1}],"biome":"minecraft:plains"}"#] {
            save(&[("generator-settings", good)]).unwrap();
        }
        for bad in ["{", "minecraft:stone;minecraft:plains", "[]", "null", " ", "｛｝"] {
            assert!(matches!(save(&[("generator-settings", bad)]), Err(Refused::Fields { .. })), "{bad}");
        }
        save(&[("management-server-secret", "短的")]).unwrap();
        assert!(save(&[("management-server-enabled", "true")]).is_err());
        save(&[("management-server-enabled", "true"), ("management-server-secret", &"a1".repeat(20))]).unwrap();
        assert!(save(&[("management-server-secret", "短的")]).is_err());
    }

    #[test]
    fn icons_are_checked() {
        let (_dir, _, folder, config) = setup();
        let make = |width: u32, height: u32| {
            let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
            png.extend(width.to_be_bytes());
            png.extend(height.to_be_bytes());
            png.extend([0; 20]);
            png
        };
        set_icon(&folder, &config, &make(64, 64)).unwrap();
        let before = fs::read(folder.files(&config).join("server-icon.png")).unwrap();
        for bad in [make(65, 64), make(64, 1), b"\xff\xd8\xff".to_vec(), vec![], [make(64, 64), vec![0; 1 << 20]].concat()] {
            assert!(set_icon(&folder, &config, &bad).is_err());
        }
        assert_eq!(fs::read(folder.files(&config).join("server-icon.png")).unwrap(), before);
    }
}
