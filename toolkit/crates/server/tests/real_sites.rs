//! 真的連到 Mojang、FabricMC 和 PaperMC（更新計畫 v6.1 的 P6-T2 第 6、7 項）。
//!
//! 平常不跑：`cargo test -p anvilkit-server --test real_sites -- --ignored --nocapture`。
//! 只下載、核對，再產生設定檔；**沒有同意 EULA，所以不會啟動伺服器**。

use anvilkit_component::Home;
use anvilkit_core::data::VERSIONS;
use anvilkit_server::console::Core;
use anvilkit_server::create::{Wish, create};
use anvilkit_server::fetch::Cancel;
use anvilkit_server::folder::{BackupPlan, Servers};
use anvilkit_server::mojang::Versions;
use anvilkit_server::{cores, jar, paper};

#[test]
#[ignore = "要網路"]
fn every_supported_version_is_listed() {
    let mojang = Versions::fetch().unwrap();
    let papers = paper::versions().unwrap();
    let mut without = vec![];
    for known in VERSIONS.iter().filter(|known| mojang.supported().contains(&known.version)) {
        let version = known.version;
        let loader = cores::fabric_loader(version, &Cancel::default()).unwrap();
        if !papers.iter().any(|other| other == version) {
            without.push(version);
            println!("{version}：Fabric {loader}，沒有 Paper");
            continue;
        }
        let builds = paper::builds(version).unwrap();
        let number = |build: Option<paper::Build>| build.map_or("沒有".into(), |build| build.number.to_string());
        println!("{version}：Fabric {loader}，Paper 穩定 {}，較新的測試版 {}", number(builds.stable), number(builds.test));
    }
    println!("沒有 Paper 的：{without:?}");
}

#[test]
#[ignore = "要網路，會下載約 300 MB"]
fn each_kind_is_made_from_the_real_files() {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path());
    for core in [Core::Vanilla, Core::Fabric, Core::Paper] {
        let wish = Wish { core, test_build: false, statistics: false, name: format!("{core:?}"), version: "1.21.11".into(), memory_mb: 2_048, files: None, backup: BackupPlan::default() };
        let folder = create(&home, &wish, &Cancel::default(), &|_| {}).unwrap();
        let config = folder.config().unwrap();
        let files = folder.files(&config);
        assert_eq!(jar::about(&folder.game_jar(&config)).unwrap().version, "1.21.11");
        assert!(std::fs::read_to_string(files.join("eula.txt")).unwrap().contains("eula=false"));
        assert!(std::fs::metadata(folder.lang_file()).unwrap().len() > 100_000);
        println!("{core:?}：第 {:?} 版，參數 {:?}", config.build, cores::arguments(&folder, &config).unwrap().last());
    }
    assert_eq!(Servers::new(&home).list().len(), 3);
}
