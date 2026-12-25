//! 場所と設定。製品の代わりに、中身だけのファイルを置く。

use std::env::consts::EXE_SUFFIX;
use std::fs;
use std::path::{Path, PathBuf};

use runner::place::Place;
use runner::settings::Settings;
use serde_json::{Value, json};

struct Stage(PathBuf);

impl Stage {
    fn new(name: &str) -> Stage {
        let name = format!("{name}-{}", std::process::id());
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        fs::create_dir_all(dir.join("acz/web")).unwrap();
        for (name, text) in [
            ("relay.bin", "relay"),
            ("kbp.bin", "kbp"),
            ("acz/acz.bin", "acz"),
            ("acz/web/index.js", "web"),
        ] {
            fs::write(dir.join(name), text).unwrap();
        }
        Stage(dir)
    }

    fn load(&self, text: &str) -> Result<Settings, String> {
        let path = self.0.join("igk.toml");
        fs::write(&path, text).unwrap();
        Settings::load(&path)
    }

    fn settings(&self) -> Settings {
        let head = "relay = \"relay.bin\"\ncontracts = \"contracts\"\nplaces = \"places\"\n";
        self.load(&format!(
            "{head}[kbp]\nexe = \"kbp.bin\"\nstand_in = false\n\
             [acz]\nexe = \"acz.bin\"\nfolder = \"acz\"\nstand_in = true\n"
        ))
        .unwrap()
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn read(path: PathBuf) -> String {
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn a_place_holds_its_own_products_relays_and_remote() {
    let stage = Stage::new("holds");
    let settings = stage.settings();
    let fault = json!({"name": "a"});
    let place = Place::create(&settings, "one", &["kbp", "acz"], &[&fault]).unwrap();
    let at = |name: &str| place.dir.join(name);

    // 本物は、製品ごとに別のフォルダに置く。隣に置くと、中継役を通らずに見つかる。
    assert_eq!(read(at(&format!("real/kbp/kbp{EXE_SUFFIX}"))), "kbp");
    assert_eq!(read(at("real/acz/acz.bin")), "acz");
    assert_eq!(read(at("real/acz/web/index.js")), "web");
    // 使わない製品の中継役も置く。置かないと、利用者が入れた本物が見つかる。
    for product in ["wmh", "kbp", "acz"] {
        assert_eq!(read(place.relay(product)), "relay");
    }
    let relay: Value = serde_json::from_str(&read(at("relay/relay.json"))).unwrap();
    let names: Vec<&String> = relay["real"].as_object().unwrap().keys().collect();
    assert_eq!(names, ["acz", "kbp"]);
    // 場所の中のものに書くと、元も変わり得る。変わったことを、見落とさない。
    settings.unchanged().unwrap();
    fs::write(at("real/acz/web/index.js"), "changed").unwrap();
    assert_eq!(read(stage.0.join("acz/web/index.js")), "changed");
    assert!(settings.unchanged().unwrap_err().contains("acz"));
    fs::write(at("real/acz/web/index.js"), "web").unwrap();
    settings.unchanged().unwrap();
    let faults: Value = serde_json::from_str(&read(at("relay/faults.json"))).unwrap();
    assert_eq!(faults, json!({"faults": [{"name": "a"}]}));
    assert!(at("remote.git/HEAD").is_file());
    assert!(at("data/cosmos").is_dir());

    // 前の残りを、使い回さない。
    assert!(Place::create(&settings, "one", &["kbp"], &[]).is_err());
    let other = Place::create(&settings, "two", &["kbp"], &[]).unwrap();
    assert!(!other.dir.join("relay/faults.json").exists());
    // 指定のない製品は使えない。
    assert!(Place::create(&settings, "three", &["wmh"], &[]).is_err());

    place.remove().unwrap();
    assert!(!place.dir.exists() && other.dir.exists());
}

#[test]
fn a_data_root_outside_the_place_stops_the_call() {
    let stage = Stage::new("roots");
    let place = Place::create(&stage.settings(), "one", &["kbp"], &[]).unwrap();
    let check = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        place.check_roots(&place.env().unwrap(), &args)
    };
    let outside = stage.0.to_string_lossy().into_owned();
    let inside = place.dir.join("data/new").to_string_lossy().into_owned();
    check(&["init"]).unwrap();
    check(&["init", "--data", &inside]).unwrap();
    check(&["init", "--database", &outside]).unwrap();
    for args in [
        &["init", "--data", &outside] as &[&str],
        &["init", &format!("--data={outside}")],
        &["init", "--data", "../../.."],
    ] {
        assert!(check(args).unwrap_err().contains("場所の外"), "{args:?}");
    }

    let config = place.dir.join("config/cosmos.toml");
    let root = |path: &str| fs::write(&config, format!("data_root = '{path}'\n")).unwrap();
    root(&inside);
    check(&["version"]).unwrap();
    root(&outside);
    assert!(check(&["version"]).is_err());
    fs::write(&config, "data_root = 1").unwrap();
    assert!(check(&["version"]).is_err());
    fs::remove_file(&config).unwrap();

    // 置くのは、場所の中の、まだないファイルだけ。
    let planted = place.plant("work/a/b", "中身").unwrap();
    assert_eq!(read(planted.into()), "中身");
    assert!(place.plant("work/a/b", "").is_err());
    assert!(place.plant("../outside", "").is_err());
    assert!(!stage.0.join("places/outside").exists());

    // フォルダを、外へのリンクに替えたもの。リンクを作れない環境では、この部分だけ試さない。
    let file = place.dir.join("turn/a.json");
    fs::write(&file, "中身").unwrap();
    assert_eq!(place.read_file(&file).unwrap(), "中身".as_bytes());
    let data = place.dir.join("data/cosmos");
    fs::remove_dir(&data).unwrap();
    if link(&stage.0, &data) {
        assert!(check(&["version"]).is_err());
        // 製品が、書き出し先をリンクに替えても、外のファイルは読まない。
        assert!(place.read_file(&data.join("kbp.bin")).is_err());
        assert!(place.read_file(&data).is_err());
    }
}

/// 壊すのは、場所の中の、WMHのDBだけ。DBでないものと、外へのリンクの先には、書かない。
#[test]
fn only_the_database_of_the_place_is_broken() {
    let stage = Stage::new("break");
    let place = Place::create(&stage.settings(), "one", &["kbp"], &[]).unwrap();
    assert!(place.break_wmh().is_err());
    let folder = place.dir.join("data/cosmos/main/underworld");
    fs::create_dir_all(&folder).unwrap();
    let (file, good) = (folder.join("wmh.sqlite3"), "SQLite format 3\0中身");
    fs::write(&file, "ほかのもの").unwrap();
    assert!(place.break_wmh().is_err());
    assert_eq!(read(file.clone()), "ほかのもの");
    fs::write(&file, good).unwrap();
    place.break_wmh().unwrap();
    assert_eq!(fs::read(&file).unwrap(), vec![0xFF; good.len()]);

    // 失うのも同じ。DBでなくなったものは、消さない。
    assert!(place.lose("wmh").is_err() && place.lose("acz").is_err());
    fs::write(&file, good).unwrap();
    place.lose("wmh").unwrap();
    assert!(!folder.exists() && place.dir.join("data/cosmos/main").exists());

    let outside = stage.0.join("wmh.sqlite3");
    fs::write(&outside, good).unwrap();
    if link(&stage.0, &folder) {
        assert!(place.break_wmh().is_err() && place.lose("wmh").is_err());
        assert_eq!(read(outside), good);
    }
}

/// 鍵も、場所の中の、製品が作ったものだけを取る。持っている間は、ほかからは取れない。
#[test]
fn only_the_lock_of_the_place_is_held() {
    let stage = Stage::new("hold");
    let place = Place::create(&stage.settings(), "one", &["kbp"], &[]).unwrap();
    let folder = place.dir.join("data/cosmos/main/underworld");
    fs::create_dir_all(&folder).unwrap();
    assert!(place.hold("wmh").is_err() && !folder.join("lock").exists());
    fs::write(folder.join("lock"), "").unwrap();
    let held = place.hold("wmh").unwrap();
    assert!(place.hold("wmh").is_err() && place.hold("acz").is_err());
    held.unlock().unwrap();
    drop(place.hold("wmh").unwrap());

    let outside = stage.0.join("lock");
    fs::write(&outside, "").unwrap();
    fs::remove_dir_all(&folder).unwrap();
    if link(&stage.0, &folder) {
        assert!(place.hold("wmh").unwrap_err().contains("場所の外を指す"));
    }
}

#[cfg(windows)]
fn link(to: &Path, at: &Path) -> bool {
    // ジャンクションは、特別な権限がなくても作れる。
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .args([at, to])
        .output();
    made.is_ok_and(|output| output.status.success())
}

#[cfg(not(windows))]
fn link(to: &Path, at: &Path) -> bool {
    std::os::unix::fs::symlink(to, at).is_ok()
}

#[test]
fn settings_know_what_they_run() {
    let stage = Stage::new("settings");
    let settings = stage.settings();
    // `kbp` の照合値。
    let kbp = &settings.products["kbp"];
    assert_eq!(kbp.exe_sha256.len(), 64);
    assert_eq!(kbp.exe_sha256, kbp.sha256);
    assert!(!kbp.stand_in && settings.products["acz"].stand_in);
    assert!(!settings.products.contains_key("wmh"));

    // 一緒に写すファイルの、中身と名前も照合する。
    settings.unchanged().unwrap();
    let web = stage.0.join("acz/web/index.js");
    fs::write(&web, "changed").unwrap();
    assert!(settings.unchanged().unwrap_err().contains("acz"));
    fs::write(&web, "web").unwrap();
    settings.unchanged().unwrap();
    fs::rename(&web, web.with_file_name("other.js")).unwrap();
    assert!(settings.unchanged().is_err());
    fs::rename(web.with_file_name("other.js"), &web).unwrap();
    fs::write(stage.0.join("relay.bin"), "changed").unwrap();
    assert!(settings.unchanged().unwrap_err().contains("中継役"));

    let head = "relay = \"relay.bin\"\ncontracts = \"c\"\n";
    for (text, why) in [
        ("", "1行目: 知らない項目か"),
        (
            &format!("{head}[kbp]\nexe = \"kbp.bin\"\n"),
            "3行目: 知らない項目か",
        ),
        (
            &format!("{head}[kbp]\nexe = \"no\"\nstand_in = true\n"),
            "照合値",
        ),
        (
            &format!("{head}[abc]\nexe = \"no\"\nstand_in = true\n"),
            "3行目: 知らない項目か",
        ),
        (
            &format!("{head}[acz]\nexe = \"../kbp.bin\"\nfolder = \"acz\"\nstand_in = true\n"),
            "中にない",
        ),
        (
            &format!("{head}[limits]\ncall = 1\n"),
            "4行目: 知らない項目か",
        ),
    ] {
        let error = stage.load(text).err().unwrap();
        assert!(error.contains(why), "{why}: {error}");
    }
    // 書き間違えた行に鍵があっても、誤りの文に出さない。
    for line in [
        "ACZ_TOKEN = \"leaked\"",
        "limits = \"leaked\"",
        "x = \"leaked",
        r#"relay = "a\"leaked" 5"#,
        r#"limits = "a\"leaked""#,
    ] {
        let error = stage.load(&format!("{line}\n{head}")).err().unwrap();
        assert!(
            error.contains("1行目") && !error.contains("leaked"),
            "{error}"
        );
    }
}
