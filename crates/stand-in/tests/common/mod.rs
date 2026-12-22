//! 代役を一時フォルダに製品の名前で置き、呼ぶための道具。

#![allow(dead_code)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

use serde_json::Value;

/// 変更の操作で、返事より先に標準エラーへ出るもの。
pub fn op_stderr(op: &str) -> String {
    format!("op: {op}\n")
}

pub fn contracts() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts")
}

pub fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

pub fn example(product: &str, name: &str) -> Value {
    read_json(&contracts().join(format!("{product}-io/examples/{name}.json")))
}

/// 名前順の、すべての例。
pub fn examples(product: &str) -> Vec<(String, Value)> {
    let mut paths: Vec<PathBuf> = fs::read_dir(contracts().join(format!("{product}-io/examples")))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .collect();
    paths.sort();
    paths
        .iter()
        .map(|path| {
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            (name, read_json(path))
        })
        .collect()
}

/// 1つの試験の場所。実行ファイル、設定、記録を置く。
pub struct Stage {
    pub dir: PathBuf,
}

impl Stage {
    pub fn new(name: &str) -> Stage {
        let dir =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Stage { dir }
    }

    /// 3製品の台本を `script` とする設定を置く。
    pub fn with_script(name: &str, script: &str) -> Stage {
        let stage = Stage::new(name);
        stage.script(script);
        stage
    }

    pub fn script(&self, script: &str) {
        self.config_at(&contracts(), script);
    }

    pub fn config_at(&self, contracts: &Path, script: &str) {
        self.config(&format!(
            "contracts = '{}'\nlog = \"calls.jsonl\"\n{script}",
            contracts.display()
        ));
    }

    pub fn config(&self, text: &str) {
        fs::write(self.dir.join("stand-in.toml"), text).unwrap();
    }

    /// 約束の環境変数を外した、代役の呼び出し。
    pub fn command(&self, name: &str, args: &[&str]) -> Command {
        let exe = self
            .dir
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        if !exe.exists() {
            let built = env!("CARGO_BIN_EXE_stand-in");
            // 写しを書き込むと、並行する起動が「使用中」で失敗することがあるため、まず結ぶ。
            fs::hard_link(built, &exe)
                .or_else(|_| fs::copy(built, &exe).map(drop))
                .unwrap();
        }
        let mut command = Command::new(exe);
        command
            .args(args)
            .current_dir(&self.dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, _) in std::env::vars_os() {
            let upper = key.to_string_lossy().to_ascii_uppercase();
            if ["WMH_", "KBP_", "ACZ_"]
                .iter()
                .any(|p| upper.starts_with(p))
            {
                command.env_remove(key);
            }
        }
        command
    }

    pub fn call(&self, name: &str, args: &[&str]) -> Output {
        self.command(name, args).output().unwrap()
    }

    pub fn log(&self) -> PathBuf {
        self.dir.join("calls.jsonl")
    }

    pub fn rows(&self) -> Vec<Value> {
        fs::read_to_string(self.log())
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

pub fn run_with_input(mut command: Command, input: &str) -> Output {
    let mut child: Child = command.stdin(Stdio::piped()).spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// 成功した呼び出しの、標準出力のJSON。
pub fn reply(output: &Output) -> Value {
    let stdout = text(&output.stdout);
    assert!(
        stdout.ends_with('\n') && stdout.lines().count() == 1,
        "標準出力は1行: {stdout:?} / {}",
        text(&output.stderr)
    );
    serde_json::from_str(&stdout).unwrap()
}
