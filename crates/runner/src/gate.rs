//! ACZ、KBP、エージェントの `git` の前に立つ門。進行役の実行ファイルを `git` の名前で置いたものが、門になる。
//!
//! ACZは、自分が動かす `git` から `GIT_*` を外し、PC全体の設定を読む。門は、読む設定の場所を場所の中に
//! 替えて、本物をそのまま動かす。引数、標準入出力、終了コードは変えない。通ったことは、毎回記録する。
//! KBPの場所では、KBPが渡した `GIT_*` を替えずに記録する（[`Reads::Given`]）。門のせいで、守りが強く見えない
//! ようにするため。場所の外の設定を読む指定なら、動かさずに断る。
//! 頼まれたときだけ、`push` を、動かす直前か、終わった直後で止める（[`hold`]）。
//! 本物の `git` が中で動かす `git` は、門を通らないが、替えた後の環境を受け継ぐ。

use std::collections::BTreeMap;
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
/// 断った記録の名前の終わりと、断ったこと。
const REFUSALS: [(&str, &str); 2] = [
    ("-refused.json", "との通信"),
    ("-config.json", "の設定を読むこと"),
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

/// 読む設定を、どう扱うか。
#[derive(Clone, Copy, PartialEq)]
pub enum Reads {
    /// 場所の中のものに替える。ACZの場所で使う。
    Inside,
    /// 渡された指定のまま動かす。場所の外を読む指定なら断る。KBPの場所で使う。
    Given,
}

/// 場所 `dir` に門を置く。`runner` は、進行役の実行ファイル。
pub fn install(dir: &Path, runner: &Path, real: &Path, reads: Reads) -> Result<(), String> {
    let gate = dir.join(format!("relay/git{EXE_SUFFIX}"));
    let given = reads == Reads::Given;
    let config = json!({"git": real, "place": dir, "given": given}).to_string();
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

/// `folder` で動かす `git` から、環境変数 `names` を外す。守りを外すときだけに使う。
pub fn strip(dir: &Path, folder: &Path, names: &[&str]) -> Result<(), String> {
    let failed = |e: &dyn std::fmt::Display| format!("門の設定を替えられない: {e}");
    let text = fs::read_to_string(dir.join(CONFIG)).map_err(|e| failed(&e))?;
    let mut config: Value = serde_json::from_str(&text).map_err(|e| failed(&e))?;
    config["strip"] = json!({"folder": folder, "names": names});
    fs::write(dir.join(CONFIG), config.to_string()).map_err(|e| failed(&e))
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
    let refused = names.iter().filter_map(|name| {
        let (_, why) = REFUSALS.iter().find(|one| name.ends_with(one.0))?;
        let args = fs::read_to_string(folder.join(name)).unwrap_or_default();
        Some(format!("`git` の門が、場所の外{why}を断った: {args}"))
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
    let inside = |to: &OsStr| under(to.as_ref(), &place) == Ok(true);
    let astray = |name: &str| given(name).is_none_or(|to| !inside(&to));
    let keeps = config["given"] == true;
    let reads = READS.into_iter().filter(|(name, _)| !keeps && astray(name));
    let reads: Vec<_> = reads.map(|(name, to)| (name, place.join(to))).collect();
    let words: Vec<String> = args.iter().map(|a| a.to_string_lossy().into()).collect();
    let at_folder = config["strip"]["folder"].as_str();
    let at_folder =
        at_folder.is_some_and(|to| words.windows(2).any(|w| w[0] == "-C" && w[1] == to));
    let strips = config["strip"]["names"].as_array().filter(|_| at_folder);
    let strips: Vec<&str> = strips
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let git = || {
        let mut command = Command::new(&real);
        command.envs(reads.iter().cloned());
        for name in &strips {
            command.env_remove(name);
        }
        command
    };
    let astray = keeps && reads_outside(&|name| std::env::var_os(name), &inside);
    let out = !astray && outside(&git, args, &place)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_err(|e| e.to_string())?.as_micros();
    let mark = match (astray, out) {
        (true, _) => REFUSALS[1].0,
        (_, true) => REFUSALS[0].0,
        _ => ".json",
    };
    let name = format!("{RECORDS}/{now}-{}{mark}", std::process::id());
    let mut told = json!(words);
    if keeps {
        let ours = std::env::vars().filter(|(name, _)| name.starts_with("GIT_"));
        told = json!({"args": words, "env": ours.collect::<BTreeMap<_, _>>(), "strips": strips});
    }
    // 記録を書けなければ、動かさない。通ったことを、数え落とさないため。
    fs::write(place.join(name), told.to_string()).map_err(|e| e.to_string())?;
    if astray {
        return Err("場所の外の設定を読む指定".into());
    }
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

/// 渡された環境で、場所の外の設定を読むか。読む所が分からなければ、読むとみなす。
///
/// 場所を指していなければ、PC全体のものは決まった場所、利用者のものは `HOME` などから探される。
fn reads_outside(
    given: &dyn Fn(&str) -> Option<OsString>,
    inside: &dyn Fn(&OsStr) -> bool,
) -> bool {
    let nothing = |to: &OsStr| ["", "/dev/null", "NUL"].iter().any(|none| to == *none);
    let fine = |name: &str| given(name).is_some_and(|to| nothing(&to) || inside(&to));
    let no_system = given("GIT_CONFIG_NOSYSTEM").is_some_and(|on| on == "1" || on == "true");
    let home = given("HOME").is_some_and(|to| inside(&to))
        && given("XDG_CONFIG_HOME").is_none_or(|to| inside(&to));
    let global = match given("GIT_CONFIG_GLOBAL") {
        Some(_) => fine("GIT_CONFIG_GLOBAL"),
        None => home,
    };
    !(global && (no_system || fine("GIT_CONFIG_SYSTEM")))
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
