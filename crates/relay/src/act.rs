//! 台本の行が起こす、待つこと。

use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

/// 記録のフォルダの `gates/<stem>.waiting` を置き、`<stem>.go` ができるまで待つ。
pub fn gate(records: &Path, stem: &str, info: &Value, limit_ms: u64) -> Result<(), String> {
    let folder = records.join("gates");
    let (next, waiting) = (
        folder.join(format!("{stem}.tmp")),
        folder.join(format!("{stem}.waiting")),
    );
    // 進行役が書きかけを読まないように、名前を変えて置く。
    fs::create_dir_all(&folder)
        .and_then(|()| fs::write(&next, format!("{info}\n")))
        .and_then(|()| fs::rename(&next, &waiting))
        .map_err(|e| format!("待ち始めの印を書けない: {e}"))?;
    let go = folder.join(format!("{stem}.go"));
    let (started, limit) = (Instant::now(), Duration::from_millis(limit_ms));
    while !go.exists() {
        if started.elapsed() >= limit {
            return Err(format!("進行役が放さないまま、上限を過ぎた: {stem}"));
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}
