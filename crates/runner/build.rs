//! 実行ファイルに、元のコミットの番号と、コミットしていない変更があるかを入れる。

use std::process::Command;

const SOURCES: [&str; 4] = ["src", "build.rs", "Cargo.toml", "../../Cargo.lock"];

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    output.status.success().then_some(text)
}

fn main() {
    let status = [&["status", "--porcelain", "--"], &SOURCES[..]].concat();
    let changed = git(&status).map(|text| (!text.is_empty()).to_string());
    let commit = git(&["rev-parse", "HEAD"]);
    println!("cargo::rustc-env=IGK_COMMIT={}", commit.unwrap_or_default());
    println!(
        "cargo::rustc-env=IGK_CHANGED={}",
        changed.unwrap_or_default()
    );
    // コミットすると、ソースが同じでも番号が変わる。
    let log = git(&["rev-parse", "--git-path", "logs/HEAD"]);
    for path in SOURCES.into_iter().chain(log.as_deref()) {
        println!("cargo::rerun-if-changed={path}");
    }
}
