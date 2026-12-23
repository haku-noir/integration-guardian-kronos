//! 試験用の製品と中継役を、設定ファイルにまとめる道具。

#![allow(dead_code)]

use std::env::consts::EXE_SUFFIX;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use runner::settings::Settings;
use serde_json::{Value, json};

pub fn launcher() -> PathBuf {
    env!("CARGO_BIN_EXE_runner").into()
}

/// 試験用の小さな製品（`examples/small.rs`）。
pub fn small() -> PathBuf {
    TOOLS.join(format!("examples/small{EXE_SUFFIX}"))
}

pub fn contracts() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts")
}

/// 中継役、代役、試験用の製品。試験を絞って流すと作られず、古いものを使ってしまうので、初めに1回作る。
static TOOLS: LazyLock<PathBuf> = LazyLock::new(|| {
    let folder = launcher().parent().unwrap().to_owned();
    let made = Command::new(env!("CARGO"))
        .args([
            "build", "--quiet", "-p", "relay", "-p", "stand-in", "--bins",
        ])
        .args(["-p", "runner", "--example", "small"])
        .arg("--target-dir")
        .arg(folder.parent().unwrap())
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .status();
    assert!(made.unwrap().success(), "試験に使うものを作れない");
    folder
});

pub fn tool(name: &str) -> PathBuf {
    TOOLS.join(format!("{name}{EXE_SUFFIX}"))
}

/// 試験ごとのフォルダ。通ったら消す。
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new(name: &str) -> Folder {
        let name = format!("{name}-{}", std::process::id());
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }

    /// 試験用の小さな製品を使う設定。`mode` は、悪くする所。
    pub fn settings(&self, products: &[(&str, Value)], limits: &str) -> Settings {
        let bundle = fs::read(contracts().join("bundle.json")).unwrap();
        let bundle: Value = serde_json::from_slice(&bundle).unwrap();
        let mut text = format!(
            "relay = {}\ncontracts = {}\nplaces = \"places\"\n[limits]\n{limits}\n",
            json!(tool("relay")),
            json!(contracts()),
        );
        for (name, mode) in products {
            let folder = self.0.join(format!("{name}-product"));
            fs::create_dir_all(&folder).unwrap();
            let exe = format!("{name}{EXE_SUFFIX}");
            fs::hard_link(small(), folder.join(&exe)).unwrap();
            let mut mode = mode.clone();
            mode["contract"] = bundle["contract"].clone();
            fs::write(folder.join("mode.json"), mode.to_string()).unwrap();
            text += &format!(
                "[{name}]\nexe = \"{exe}\"\nfolder = \"{name}-product\"\nstand_in = true\n"
            );
        }
        let path = self.0.join("igk.toml");
        fs::write(&path, text).unwrap();
        let mut settings = Settings::load(&path).unwrap();
        settings.launcher = launcher();
        settings
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
