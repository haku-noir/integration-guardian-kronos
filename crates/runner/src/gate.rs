//! ACZとエージェントの `git` の前に立つ門。進行役の実行ファイルを `git` の名前で置いたものが、門になる。
//!
//! ACZは、自分が動かす `git` から `GIT_*` を外し、PC全体の設定を読む。門は、読む設定の場所を場所の中に
//! 替えて、本物をそのまま動かす。引数、標準入出力、終了コードは変えない。通ったことは、毎回記録する。
//! 頼まれたときだけ、`push` を、動かす直前か、終わった直後で止める（[`hold`]）。
//! 本物の `git` が中で動かす `git` は、門を通らないが、替えた後の環境を受け継ぐ。

use std::env::consts::EXE_SUFFIX;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf, absolute};
use std::process::Command;
use std::thread;
use std::time::Duration;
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
/// ほかのリポジトリとやり取りする命令。
const OUTWARD: [&str; 7] = [
    "push",
    "fetch",
    "pull",
    "clone",
    "ls-remote",
    "send-pack",
    "fetch-pack",
];
/// 後ろに値が続く、命令の前の指定。
const VALUED: [&str; 7] = [
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--config-env",
    "--attr-source",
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

/// `push` を止める所。本物を動かす直前と、終わって返す直前。
#[derive(Clone, Copy)]
pub enum Hold {
    Before,
    After,
}

impl Hold {
    fn sign(self, dir: &Path) -> PathBuf {
        dir.join(match self {
            Hold::Before => "relay/hold-before",
            Hold::After => "relay/hold-after",
        })
    }

    /// 頼まれていれば、放されるまで待つ。
    fn wait(self, dir: &Path) -> Result<(), String> {
        let sign = self.sign(dir);
        if sign.exists() {
            fs::write(sign.with_extension("reached"), "").map_err(|e| e.to_string())?;
        }
        while sign.exists() {
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}

/// 次の `push` から、そこで止める。
pub fn hold(dir: &Path, at: Hold) -> Result<(), String> {
    fs::write(at.sign(dir), "").map_err(|e| format!("門に、止めるように頼めない: {e}"))
}

/// 止まっている `push` があるか。
pub fn held(dir: &Path, at: Hold) -> bool {
    at.sign(dir).with_extension("reached").exists()
}

/// 止めるのをやめる。止まっているものは、先へ進む。
pub fn release(dir: &Path, at: Hold) -> Result<(), String> {
    fs::remove_file(at.sign(dir)).map_err(|e| format!("門を放せない: {e}"))
}

/// 門を通さずに呼ぶ、本物の `git`。門のない場所では、`PATH` から探す。
pub fn real(dir: &Path) -> Result<PathBuf, String> {
    let Ok(config) = fs::read_to_string(dir.join(CONFIG)) else {
        return Ok("git".into());
    };
    let config: Value = serde_json::from_str(&config).map_err(|e| format!("門の設定: {e}"))?;
    config["git"]
        .as_str()
        .map(PathBuf::from)
        .ok_or("門の設定に、`git` がない".into())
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
    let refused = names.iter().filter(|name| name.ends_with("-refused.json"));
    let refused = refused.map(|name| {
        let args = fs::read_to_string(folder.join(name)).unwrap_or_default();
        format!("`git` の門が、場所の外との通信を断った: {args}")
    });
    (names.len(), refused.collect())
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
    let git = || {
        let mut command = Command::new(&real);
        command.envs(reads.iter().cloned());
        command
    };
    let out = outside(&git, args, &place)?;
    let words: Vec<String> = args.iter().map(|a| a.to_string_lossy().into()).collect();
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_err(|e| e.to_string())?.as_micros();
    let mark = if out { "-refused" } else { "" };
    let name = format!("{RECORDS}/{now}-{}{mark}.json", std::process::id());
    // 記録を書けなければ、動かさない。通ったことを、数え落とさないため。
    fs::write(place.join(name), json!(words).to_string()).map_err(|e| e.to_string())?;
    if out {
        return Err("送り先が、試験の場所の外".into());
    }
    let sends = act(&words).is_some_and(|at| words[at] == "push");
    if sends {
        Hold::Before.wait(&place)?;
    }
    let status = git().args(args).status().map_err(|e| e.to_string())?;
    if sends {
        Hold::After.wait(&place)?;
    }
    Ok(status.code().unwrap_or(REFUSED))
}

/// 命令（`push` など）が、何番目の引数か。
fn act(words: &[String]) -> Option<usize> {
    let mut at = 0;
    while words.get(at)?.starts_with('-') {
        at += 1 + usize::from(VALUED.contains(&words[at].as_str()));
    }
    Some(at)
}

/// 場所の外のリポジトリと、やり取りしようとしているか。読み取れない書き方は、外とみなす。
fn outside(git: &dyn Fn() -> Command, args: &[OsString], place: &Path) -> Result<bool, String> {
    let words: Vec<String> = args.iter().map(|a| a.to_string_lossy().into()).collect();
    let Some(at) = act(&words).filter(|at| OUTWARD.contains(&words[*at].as_str())) else {
        return Ok(false);
    };
    let act = &words[at];
    // 書き方を広げるだけで、通信しない。
    if act == "ls-remote" && words.iter().any(|word| word == "--get-url") {
        return Ok(false);
    }
    let ask = |more: &[&str]| -> Result<Vec<String>, String> {
        let told = git().args(&args[..at]).args(more).output();
        let told = told.map_err(|e| e.to_string())?.stdout;
        let told = String::from_utf8_lossy(&told);
        Ok(told.lines().map(str::to_owned).collect())
    };
    let named = ask(&["remote"])?;
    let given: Vec<&String> = words[at + 1..]
        .iter()
        .filter(|w| !w.starts_with('-'))
        .collect();
    let mut urls = Vec::new();
    for (index, one) in given.iter().enumerate() {
        let far = one.contains("://") || one.contains("::") || Path::new(one).is_absolute();
        if index == 0 && !named.contains(one) {
            urls.extend(ask(&["ls-remote", "--get-url", "--", one])?);
        } else if far || one.starts_with("..") {
            urls.push((*one).clone());
        }
    }
    let used = |name: &&String| given.first().is_none_or(|first| first == name);
    for name in named.iter().filter(used) {
        urls.extend(ask(&["remote", "get-url", "--all", name])?);
        urls.extend(ask(&["remote", "get-url", "--all", "--push", name])?);
    }
    Ok(urls.is_empty() || !urls.iter().all(|url| within(url, place)))
}

/// 送り先が、場所の中のフォルダか。
fn within(url: &str, place: &Path) -> bool {
    // エージェントのpushでは、ACZの仲介役を指す印が、前に付く。
    let url = url.trim_start_matches("acz::");
    let url = url.strip_prefix("file:///").unwrap_or(url);
    let host = url.find(':').is_some_and(|at| at != 1);
    !host
        && !url.starts_with("//")
        && !url.starts_with(r"\\")
        && under(url.as_ref(), place) == Ok(true)
}
