//! ACZとエージェントの `git` の前に立つ門。進行役の実行ファイルを `git` の名前で置いたものが、門になる。
//!
//! ACZは、自分が動かす `git` から `GIT_*` を外し、PC全体の設定を読む。門は、読む設定の場所を場所の中に
//! 替えて、本物をそのまま動かす。引数、標準入出力、終了コードは変えない。通ったことは、毎回記録する。
//! 本物の `git` が中で動かす `git` は、門を通らないが、替えた後の環境を受け継ぐ。

use std::env::consts::EXE_SUFFIX;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf, absolute};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::place::under;
use crate::settings::files;

/// 門の隣に置く設定。本物の `git` と、場所のフォルダを書く。
const CONFIG: &str = "relay/gate.json";
const RECORDS: &str = "records/git";
/// 読む設定の場所。
const READS: [(&str, &str); 2] = [
    ("GIT_CONFIG_SYSTEM", "relay/gitconfig"),
    ("GIT_CONFIG_GLOBAL", "home/.gitconfig"),
];
/// 門が、動かさずに終わるときの終了コード。
const REFUSED: i32 = 125;

/// `PATH` で初めに見つかる、門ではない `git` の絶対パス。
pub fn find(path: &OsStr) -> Result<PathBuf, String> {
    let real = std::env::split_paths(path)
        .filter(|folder| !folder.join("gate.json").exists())
        .map(|folder| folder.join(format!("git{EXE_SUFFIX}")))
        .find(|exe| exe.is_file());
    absolute(real.ok_or("`git` が見つからない")?).map_err(|e| format!("`git` の場所: {e}"))
}

/// 場所 `dir` に門を置く。`runner` は、進行役の実行ファイル。
pub fn install(dir: &Path, runner: &Path, real: &Path) -> Result<(), String> {
    let gate = dir.join(format!("relay/git{EXE_SUFFIX}"));
    let config = json!({"git": real, "place": dir}).to_string();
    fs::create_dir_all(dir.join(RECORDS))
        .and_then(|()| crate::place::link(runner, &gate))
        .and_then(|()| fs::write(dir.join(CONFIG), config))
        .and_then(|()| fs::write(dir.join(READS[0].1), ""))
        .map_err(|e| format!("`git` の門を置けない: {e}"))
}

/// 門を通った回数と、試験の側の誤り。
///
/// 1回も通っていなければ、別の道で `git` が動いていて、閉じ込めたとは言えない。
pub fn passed(dir: &Path) -> (usize, Vec<String>) {
    let folder = dir.join(RECORDS);
    let names = match files(&folder) {
        Ok(names) if names.is_empty() => {
            return (0, vec!["`git` の門を、1回も通っていない".into()]);
        }
        Ok(names) => names,
        Err(message) => return (0, vec![message]),
    };
    (names.len(), Vec::new())
}

/// この実行ファイルが門として呼ばれたなら、本物を動かし、その終了コードを返す。
pub fn enter(args: &[OsString]) -> Option<i32> {
    let me = std::env::current_exe().ok()?;
    (me.file_stem()? == "git").then(|| {
        run(&me, args).unwrap_or_else(|message| {
            eprintln!("`git` の門: {message}");
            REFUSED
        })
    })
}

fn run(me: &Path, args: &[OsString]) -> Result<i32, String> {
    let config = fs::read_to_string(me.with_file_name("gate.json")).map_err(|e| e.to_string())?;
    let config: Value = serde_json::from_str(&config).map_err(|e| e.to_string())?;
    let at = |key: &str| config[key].as_str().map(PathBuf::from).ok_or("設定がない");
    let (real, place) = (at("git")?, at("place")?);
    let given = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let astray = |name: &str| given(name).is_none_or(|to| under(to.as_ref(), &place) != Ok(true));
    let reads = READS.into_iter().filter(|(name, _)| astray(name));
    let reads: Vec<_> = reads.map(|(name, to)| (name, place.join(to))).collect();
    let words: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_err(|e| e.to_string())?.as_micros();
    let name = format!("{RECORDS}/{now}-{}.json", std::process::id());
    // 記録を書けなければ、動かさない。通ったことを、数え落とさないため。
    fs::write(place.join(name), json!(words).to_string()).map_err(|e| e.to_string())?;
    let status = Command::new(real)
        .envs(reads)
        .args(args)
        .status()
        .map_err(|e| e.to_string())?;
    Ok(status.code().unwrap_or(REFUSED))
}
