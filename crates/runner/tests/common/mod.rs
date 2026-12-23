//! 試験用の製品と中継役を、設定ファイルにまとめる道具。

#![allow(dead_code)]

use std::env::consts::EXE_SUFFIX;
use std::fs;
use std::path::{Path, PathBuf};

pub fn launcher() -> PathBuf {
    env!("CARGO_BIN_EXE_runner").into()
}

/// 試験用の小さな製品（`examples/small.rs`）。
pub fn small() -> PathBuf {
    launcher().with_file_name(format!("examples/small{EXE_SUFFIX}"))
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
}

impl Drop for Folder {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
