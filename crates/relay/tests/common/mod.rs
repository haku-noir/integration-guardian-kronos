//! 中継役を試験する場所と、呼び出しの道具。

#![allow(dead_code)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const LIMIT: Duration = Duration::from_secs(60);

pub struct Stage {
    pub dir: PathBuf,
}

pub fn exe(folder: &Path, name: &str) -> PathBuf {
    folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

pub fn built() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_relay"))
        .parent()
        .unwrap()
        .to_owned()
}

/// 写しを書き込むと、並行する起動が「使用中」で失敗することがあるため、まず結ぶ。
pub fn place(from: &Path, to: &Path) {
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    fs::hard_link(from, to)
        .or_else(|_| fs::copy(from, to).map(drop))
        .unwrap();
}

pub fn contracts() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts")
}

/// 通った試験の置き場所は消す（大きな記録が残るため）。落ちた試験の分は、調べられるように残す。
impl Drop for Stage {
    fn drop(&mut self) {
        if !thread::panicking() {
            // 実行ファイルは消せないことがあるので、記録を先に消す。
            let _ = fs::remove_dir_all(self.dir.join("records"));
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

impl Stage {
    pub fn new(name: &str) -> Stage {
        let dir =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let stage = Stage { dir };
        let fake = exe(&built().join("examples"), "fake_product");
        assert!(fake.is_file(), "cargo test で、例の実行ファイルも作る");
        for product in ["wmh", "kbp", "acz"] {
            place(
                Path::new(env!("CARGO_BIN_EXE_relay")),
                &stage.relay(product),
            );
            place(&fake, &stage.real(product));
        }
        stage.config(&stage.settings());
        stage
    }

    pub fn relay(&self, name: &str) -> PathBuf {
        exe(&self.dir.join("relay"), name)
    }

    pub fn real(&self, name: &str) -> PathBuf {
        exe(&self.dir.join("real"), name)
    }

    pub fn settings(&self) -> Value {
        json!({
            "real": {"wmh": self.real("wmh"), "kbp": self.real("kbp"), "acz": self.real("acz")},
            "records": "../records",
            "contracts": contracts(),
        })
    }

    pub fn config(&self, settings: &Value) {
        fs::write(self.dir.join("relay/relay.json"), settings.to_string()).unwrap();
    }

    /// 約束の環境変数を外した呼び出し。
    pub fn command(&self, program: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(program);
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

    pub fn wmh(&self, args: &[&str]) -> Command {
        self.command(&self.relay("wmh"), args)
    }

    pub fn rows(&self) -> Vec<Value> {
        fs::read_to_string(self.dir.join("records/calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    pub fn wait_for(&self, name: &str) {
        until(name, || self.dir.join(name).exists());
    }
}

/// 起きるまで待つ。上限を過ぎたら不合格。
pub fn until(what: &str, mut happened: impl FnMut() -> bool) {
    let limit = Instant::now() + LIMIT;
    while !happened() {
        assert!(Instant::now() < limit, "起きない: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// 上限を付けて、呼び出しの終わりを待つ。
pub fn run(mut command: Command, input: Option<&[u8]>) -> Output {
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command.spawn().unwrap();
    let writer = input.map(|bytes| {
        let (mut pipe, bytes) = (child.stdin.take().unwrap(), bytes.to_vec());
        thread::spawn(move || pipe.write_all(&bytes))
    });
    let (send, receive) = mpsc::channel();
    thread::spawn(move || send.send(child.wait_with_output().unwrap()));
    let output = receive.recv_timeout(LIMIT).expect("呼び出しが終わらない");
    if let Some(writer) = writer {
        writer.join().unwrap().unwrap();
    }
    output
}

pub fn same(a: &Output, b: &Output) {
    assert_eq!(a.status.code(), b.status.code());
    assert!(a.stdout == b.stdout, "標準出力が違う");
    assert!(a.stderr == b.stderr, "標準エラーが違う");
}
