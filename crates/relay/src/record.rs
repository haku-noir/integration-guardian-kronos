//! 記録。記録のフォルダの `calls.jsonl` に、1件を1行で足す。3製品と、同時に動く呼び出しで共用する。
//!
//! `calls.lock` は、書く間の鍵と、呼び出しの番号の控えを兼ねる。

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use serde_json::{Value, json};

use crate::mask::Mask;

/// 始まりの行に番号を付けて足し、その番号を返す。
pub fn start(folder: &Path, mut row: Value) -> Result<u64, String> {
    let mut write = || -> io::Result<u64> {
        let mut lock = lock(folder)?;
        let mut last = String::new();
        lock.read_to_string(&mut last)?;
        let broken = |_| io::Error::other("番号の控え（calls.lock）が数でない");
        let call = match last.as_str() {
            "" => 1,
            text => text.trim().parse::<u64>().map_err(broken)? + 1,
        };
        // 番号は短くならないので、消さずに上から書く（途中で止まっても、空にならない）。
        lock.seek(SeekFrom::Start(0))?;
        write!(lock, "{call}")?;
        row["call"] = call.into();
        append(folder, &row)?;
        Ok(call)
    };
    write().map_err(|e| format!("記録に書けない: {e}"))
}

pub fn end(folder: &Path, row: Value) -> Result<(), String> {
    lock(folder)
        .and_then(|_lock| append(folder, &row))
        .map_err(|e| format!("終わりの記録に書けない: {e}"))
}

/// 始まりの行を書く前の誤りを、実行ファイルの隣の `relay-errors.jsonl` に足す。
/// 設定が読めないときは記録のフォルダが分からないので、隣に置く。
pub fn early_error(message: &str, at: &str) -> io::Result<()> {
    let exe = env::current_exe()?;
    let mask = Mask::from_env();
    let args = env::args_os().skip(1);
    let args: Vec<Value> = args.map(|a| mask.text(a.as_encoded_bytes())).collect();
    let row = json!({
        "at": at,
        "product": exe.file_stem().map(|name| name.to_string_lossy()),
        "args": args,
        "error": mask.text(message.as_bytes()),
    });
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(exe.with_file_name("relay-errors.jsonl"))?
        .write_all(format!("{row}\n").as_bytes())
}

/// 返したファイルを閉じると、鍵が放れる。
pub fn lock(folder: &Path) -> io::Result<File> {
    fs::create_dir_all(folder)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(folder.join("calls.lock"))?;
    file.lock()?;
    Ok(file)
}

/// 追記専用で開き、1回の書き込みで足す。
fn append(folder: &Path, row: &Value) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(folder.join("calls.jsonl"))?;
    let mut line = format!("{row}\n");
    // 前の書き込みが途中で止まっていたら、行を分けて、この行を壊さない。
    if file.metadata()?.len() > 0 {
        let mut last = [0];
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
        if last != *b"\n" {
            line.insert(0, '\n');
        }
    }
    file.write_all(line.as_bytes())
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    /// 番号を取る所が重なるように、間を空けずに呼び続ける。鍵がないと、番号が重なる。
    #[test]
    fn numbers_stay_unique_when_calls_overlap() {
        let folder = std::env::temp_dir().join(format!("relay-record-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let mut numbers: Vec<u64> = thread::scope(|scope| {
            let writers: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        (0..40)
                            .map(|_| start(&folder, json!({})).unwrap())
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            writers
                .into_iter()
                .flat_map(|w| w.join().unwrap())
                .collect()
        });
        numbers.sort();
        assert_eq!(numbers, (1..=320).collect::<Vec<u64>>());
        let text = fs::read_to_string(folder.join("calls.jsonl")).unwrap();
        assert_eq!(text.lines().count(), 320);
        assert!(
            text.lines()
                .all(|l| serde_json::from_str::<Value>(l).is_ok())
        );
        fs::remove_dir_all(folder).unwrap();
    }
}
