//! 啟動前的檢查：一次列出全部的問題（計畫 6.4）。只看，不修改檔案；
//! 唯一的例外是找不到 jar 時，先把上次換到一半的版本整理好。

use std::fs::{self, File};
use std::io;
use std::mem::zeroed;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null_mut;

use anvilkit_component::Home;
use serde::Serialize;
use serde_json::Value;
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows_sys::Win32::Networking::WinSock::{ADDRESS_FAMILY, AF_INET, AF_INET6};
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use crate::console::Core;
use crate::folder::{Config, Folder};
use crate::keeper::eula;
use crate::properties::Properties;
use crate::{cores, java, level, upgrade, worlds};

/// 剩下不到這麼多就不啟動。
const ROOM: u64 = 2 << 30;
const PORT: u16 = 25_565;
pub const PLAYER_FILES: [&str; 4] = ["whitelist.json", "ops.json", "banned-players.json", "banned-ips.json"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum Problem {
    /// 伺服器的資料夾不見了，例如隨身碟沒有接上。只會有這一個，其他的都要讀到檔案才知道。
    Folder { path: String },
    Eula,
    /// 伺服器自己的檔案不見了或壞掉，可以重新下載。
    Jar { reason: String },
    NoJava { needs: u32 },
    OldJava { found: u32, needs: u32 },
    /// 指定的位置沒有 Java。
    MissingJava,
    /// Java 不能在這個位置執行，或讀不懂路徑裡的字。
    Place { reason: String },
    Port { port: u16 },
    WorldUsed,
    WorldNewer { world: String, server: String },
    WorldBroken { reason: String },
    /// 備份過的世界不見了；現在啟動會產生全新的。
    WorldMissing { world: String },
    PlayerFile { file: String, reason: String },
    /// `free` 是剩下的位元組。
    Disk { free: u64 },
    Memory { asked_mb: u32, total_mb: u64 },
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// 這個資料夾所在的磁碟還剩多少。資料夾不存在時往上找。
pub fn free(path: &Path) -> io::Result<u64> {
    let folder = path.ancestors().find(|path| path.is_dir()).ok_or(io::ErrorKind::NotFound)?;
    let mut free = 0;
    // SAFETY: 字串以 0 結尾，只寫入區域變數。
    if unsafe { GetDiskFreeSpaceExW(wide(folder).as_ptr(), &mut free, null_mut(), null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(free)
}

/// 這台電腦有多少記憶體（MB）。
pub fn memory() -> u64 {
    // SAFETY: 全部是 0 的結構是有效的初值，大小已經填好。
    unsafe {
        let mut now: MEMORYSTATUSEX = zeroed();
        now.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut now) == 0 { 0 } else { now.ullTotalPhys >> 20 }
    }
}

/// 有別的程式在這個連接埠等連線。只看 Windows 的清單：
/// 自己占用一下來試的話，防火牆會跳出來問要不要允許 AnvilKit 使用網路。
pub fn port_used(port: u16) -> bool {
    !holders(port).is_empty()
}

/// 伺服器只用 `server-ip` 那一個位址時，別的位址上的不會衝突。沒有填或認不出來的，當成全部都用。
fn port_taken(properties: &Properties, port: u16) -> bool {
    let own: Option<IpAddr> = properties.get("server-ip").and_then(|text| text.trim().parse().ok());
    let own = own.map(|own| own.to_canonical()).filter(|own| !own.is_unspecified());
    holders(port).iter().any(|other| own.is_none_or(|own| other.is_unspecified() || *other == own))
}

/// 誰在這個連接埠等連線：它們用的位址。
fn holders(port: u16) -> Vec<IpAddr> {
    // 位址和連接埠都是網路的位元組順序；連接埠只用到前兩個位元組。
    let own = |address: IpAddr, found: u32| (u16::from_be(found as u16) == port).then(|| address.to_canonical());
    let v4 = listening::<MIB_TCPROW_OWNER_PID>(AF_INET)
        .into_iter()
        .filter_map(|row| own(Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()).into(), row.dwLocalPort));
    let v6 = listening::<MIB_TCP6ROW_OWNER_PID>(AF_INET6)
        .into_iter()
        .filter_map(|row| own(Ipv6Addr::from(row.ucLocalAddr).into(), row.dwLocalPort));
    v4.chain(v6).collect()
}

/// 正在等連線的全部清單。`Row` 要和 `family` 相符。
/// 讀不到時當成沒有；真的衝突的話，伺服器啟動時會說。
fn listening<Row: Copy>(family: ADDRESS_FAMILY) -> Vec<Row> {
    // 開頭是筆數，後面每一筆的欄位都是 4 的倍數，所以用 `u32` 放。
    let mut table: Vec<u32> = vec![0; 1_024];
    // 讀的時候可能剛好變多，所以多試幾次。
    for _ in 0..5 {
        let mut size = (table.len() * 4) as u32;
        // SAFETY: 最多只寫入 `size` 個位元組，也就是 `table` 的長度。
        let code = unsafe {
            GetExtendedTcpTable(table.as_mut_ptr().cast(), &mut size, 0, family.into(), TCP_TABLE_OWNER_PID_LISTENER, 0)
        };
        match code {
            NO_ERROR => {
                let count = table[0] as usize;
                let rows = table[1..].chunks_exact(size_of::<Row>() / 4).take(count);
                // SAFETY: 每一塊剛好是一筆的大小，內容都是整數，任何值都有效。
                return rows.map(|one| unsafe { one.as_ptr().cast::<Row>().read_unaligned() }).collect();
            }
            ERROR_INSUFFICIENT_BUFFER => table = vec![0; size as usize / 4 + 256],
            _ => break,
        }
    }
    vec![]
}

/// 世界正被別的 Minecraft 使用：它會一直鎖著 `session.lock`。
pub fn world_used(world: &Path) -> bool {
    let Ok(file) = File::options().read(true).write(true).open(world.join("session.lock")) else { return false };
    matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock))
}

/// `text` 是 `server-port` 那一欄。
pub fn port(text: Option<&str>) -> u16 {
    text.and_then(|text| text.trim().parse().ok()).unwrap_or(PORT)
}

/// 玩家檔讀得懂嗎；沒有這個檔案是正常的。
fn player_file(path: &Path) -> Result<(), String> {
    let text = match fs::read(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    // 記事本可能在開頭加上 BOM，伺服器照樣讀得懂。
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&text);
    match serde_json::from_slice::<Value>(text) {
        Ok(Value::Array(_)) => Ok(()),
        Ok(_) => Err("內容不是清單".into()),
        Err(e) if text.is_empty() => Err(format!("檔案是空的（{e}）")),
        Err(e) => Err(e.to_string()),
    }
}

pub fn check(home: &Home, folder: &Folder, config: &Config) -> Vec<Problem> {
    let files = folder.files(config);
    if !files.is_dir() {
        return vec![Problem::Folder { path: files.display().to_string() }];
    }
    let mut found = Vec::new();
    if !eula(&files) {
        found.push(Problem::Eula);
    }
    let (mut about, mut broken) = cores::look(folder, config);
    // 換版本時在兩次改名之間斷電，jar 就不在原來的名稱。不先整理的話，永遠不能按「啟動」。
    if broken.is_some()
        && let Ok(Some(_lock)) = folder.lock()
        && upgrade::recover(folder).is_ok()
    {
        (about, broken) = cores::look(folder, config);
    }
    found.extend(broken.map(|reason| Problem::Jar { reason }));
    if let Some(about) = &about {
        let needs = about.java.major_version;
        match java::find(home, &about.java, config.java.as_deref()) {
            None => found.push(Problem::NoJava { needs }),
            Some(java) if !java.is_file() => found.push(Problem::MissingJava),
            Some(java) => match java::major(&java) {
                Some(major) if major < needs => found.push(Problem::OldJava { found: major, needs }),
                _ => {}
            },
        }
    }
    // 自己的 Java 和 Fabric 的函式庫都放在 AnvilKit 的資料夾。
    let own = (config.java.is_none() || config.core == Core::Fabric).then_some(home.path());
    let places = [own, config.java.as_deref()].into_iter().flatten().map(java::runs_from);
    if let Some(reason) = [java::runs_in(&files)].into_iter().chain(places).find_map(Result::err) {
        found.push(Problem::Place { reason });
    }
    let properties = Properties::parse(&fs::read(files.join("server.properties")).unwrap_or_default());
    let port = port(properties.get("server-port"));
    if port_taken(&properties, port) {
        found.push(Problem::Port { port });
    }
    let world = files.join(properties.get("level-name").filter(|name| !name.is_empty()).unwrap_or("world"));
    if level::there(&world) {
        if world_used(&world) {
            found.push(Problem::WorldUsed);
        }
        // `level.dat` 壞了，但是舊的還好時，遊戲自己會恢復，不能叫使用者還原備份。
        match level::read_any(&world) {
            Ok(level) => {
                if let (Some(about), Some(version)) = (&about, level.data_version)
                    && version > about.world
                {
                    let world = level.version.unwrap_or_else(|| version.to_string());
                    found.push(Problem::WorldNewer { world, server: about.version.clone() });
                }
            }
            Err(e) => found.push(Problem::WorldBroken { reason: e.to_string() }),
        }
    }
    if let Some(world) = worlds::missing(folder, config) {
        found.push(Problem::WorldMissing { world });
    }
    for file in PLAYER_FILES {
        if let Err(reason) = player_file(&files.join(file)) {
            found.push(Problem::PlayerFile { file: file.into(), reason });
        }
    }
    if let Ok(free) = free(&files)
        && free < ROOM
    {
        found.push(Problem::Disk { free });
    }
    let total_mb = memory();
    if total_mb > 0 && u64::from(config.memory_mb) + 2_048 > total_mb {
        found.push(Problem::Memory { asked_mb: config.memory_mb, total_mb });
    }
    found
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr, TcpListener, TcpStream};

    use super::*;

    /// 只給本機連的也要看得到；關掉之後就不算。
    #[test]
    fn a_port_with_a_listener_is_used() {
        let v4 = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        // 有些電腦關掉了 IPv6。
        let v6 = TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).ok();
        for listener in [Some(v4), v6].into_iter().flatten() {
            let port = listener.local_addr().unwrap().port();
            assert!(port_used(port), "{listener:?}");
            drop(listener);
            assert!(!port_used(port));
        }
    }

    fn setup(properties: &str) -> (tempfile::TempDir, Folder, Config) {
        let dir = tempfile::tempdir().unwrap();
        let folder = crate::folder::Servers::new(&Home::at(dir.path())).folder("a").unwrap();
        let config = Config::new("a", "1.21.11");
        fs::create_dir_all(folder.files(&config)).unwrap();
        fs::write(folder.files(&config).join("server.properties"), properties).unwrap();
        (dir, folder, config)
    }

    /// 伺服器指定了位址時，別的程式在另一個位址用同一個連接埠不衝突。
    #[test]
    fn the_same_port_on_another_address_is_free() {
        let other = TcpListener::bind((Ipv4Addr::new(127, 0, 0, 2), 0)).unwrap();
        let port = other.local_addr().unwrap().port();
        assert!(TcpListener::bind((Ipv4Addr::new(127, 0, 0, 3), port)).is_ok());
        for (ip, taken) in [("127.0.0.3", false), ("127.0.0.2", true), (" 127.0.0.2 ", true), ("", true), ("0.0.0.0", true), ("不是位址", true)] {
            let (dir, folder, config) = setup(&format!("server-ip={ip}\nserver-port={port}\n"));
            let found = check(&Home::at(dir.path()), &folder, &config);
            assert_eq!(found.contains(&Problem::Port { port }), taken, "{ip:?} {found:?}");
        }
    }

    /// 停電最常弄壞的是 `level.dat`。遊戲自己會改用 `level.dat_old`，所以不能叫使用者還原備份。
    #[test]
    fn a_broken_level_with_a_good_old_one_can_start() {
        let (dir, folder, config) = setup("");
        let world = folder.files(&config).join("world");
        let broken = || {
            let found = check(&Home::at(dir.path()), &folder, &config);
            found.iter().any(|problem| matches!(problem, Problem::WorldBroken { .. }))
        };
        level::fake(&world, 4671, "a");
        fs::copy(world.join("level.dat"), world.join("level.dat_old")).unwrap();
        assert!(!broken());
        for bad in ["", "壞掉"] {
            fs::write(world.join("level.dat"), bad).unwrap();
            assert!(!broken(), "{bad:?}");
        }
        fs::remove_file(world.join("level.dat")).unwrap();
        assert!(!broken());
        fs::write(world.join("level.dat_old"), "").unwrap();
        assert!(broken());
    }

    /// 填了 `server-ip` 時，只有同一個位址（或用全部位址的程式）才會衝突。
    #[test]
    fn a_listener_on_another_address_is_not_in_the_way() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let taken = |text: &str| port_taken(&Properties::parse(text.as_bytes()), port);
        for text in ["", "server-ip=\n", "server-ip=127.0.0.1\n", "server-ip=0.0.0.0\n", "server-ip=localhost\n"] {
            assert!(taken(text), "{text}");
        }
        assert!(!taken("server-ip=127.0.0.2\n"));
        // 真的可以同時使用。
        drop(TcpListener::bind((Ipv4Addr::new(127, 0, 0, 2), port)).unwrap());
    }

    /// 連出去的連線也有連接埠，但不是在等別人連進來。
    #[test]
    fn a_connection_is_not_a_listener() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        assert!(!port_used(stream.local_addr().unwrap().port()));
    }
}
