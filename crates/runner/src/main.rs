//! 進行役の入口。

use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::path::PathBuf;
use std::process::exit;
use std::thread;

use runner::settings::Settings;
use runner::{process, scenarios, suite};

const USAGE: &str = "使い方:
  runner run --settings <設定> --out <結果のフォルダ> [--only <番号>]... [--jobs <同時に流す数>]
  runner list";
/// 使い方の誤りも、何も確かめていないので、無効と同じにする。
const INVALID: i32 = 2;

fn main() {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let (command, rest) = match args.split_first() {
        Some((command, rest)) => (command.to_string_lossy(), rest),
        None => ("".into(), &args[..]),
    };
    let result = match &*command {
        // 進行役が、呼び出しごとに自分で使う。
        "launch" => Ok(process::launch(rest)),
        "list" => {
            for scenario in scenarios::all() {
                println!("{}\t{}", scenario.plan.id, scenario.plan.title);
            }
            Ok(0)
        }
        "run" => run(rest),
        _ => Err(USAGE.to_owned()),
    };
    exit(result.unwrap_or_else(|message| {
        eprintln!("{message}");
        INVALID
    }));
}

fn run(args: &[OsString]) -> Result<i32, String> {
    let (mut settings, mut out, mut only) = (None, None, Vec::new());
    let mut jobs = thread::available_parallelism().map_or(2, |n| n.get() / 2);
    for pair in args.chunks(2) {
        let [name, value] = pair else {
            return Err(USAGE.to_owned());
        };
        let text = value.to_string_lossy();
        match &*name.to_string_lossy() {
            "--settings" => settings = Some(PathBuf::from(value)),
            "--out" => out = Some(PathBuf::from(value)),
            "--only" => only.push(text.into_owned()),
            "--jobs" => jobs = text.parse().map_err(|_| USAGE.to_owned())?,
            _ => return Err(USAGE.to_owned()),
        }
    }
    let (Some(settings), Some(out)) = (settings, out) else {
        return Err(USAGE.to_owned());
    };
    let mut chosen = scenarios::all();
    let known = |id: &String| chosen.iter().any(|s| s.plan.id == id);
    if let Some(id) = only.iter().find(|id| !known(id)) {
        return Err(format!("ないシナリオ: {id}"));
    }
    let whole = only.is_empty();
    chosen.retain(|s| whole || only.iter().any(|id| s.plan.id == id));

    // 同時に始めた実行が、互いの結果を上書きしないように、終わるまで押さえる。
    fs::create_dir_all(&out).map_err(|e| format!("結果のフォルダを作れない: {e}"))?;
    // 前からあるファイルなら、中身は変えない。
    let mut options = File::options();
    let options = options.create(true).truncate(false).write(true);
    let lock = options.open(out.join("runner.lock"));
    let lock = lock.map_err(|e| format!("結果のフォルダを使えない: {e}"))?;
    lock.try_lock()
        .map_err(|_| "結果のフォルダを、ほかの実行が使っている")?;
    // 前の結果を、今回のものと取り違えないようにする。
    if out.join("result.json").exists() || out.join("passed.json").exists() {
        return Err("結果のフォルダに、前の結果がある".into());
    }
    let report = suite::run(&Settings::load(&settings)?, &chosen, jobs);
    print!("{}", report.table(whole));
    report.write(&out, whole)?;
    Ok(report.exit())
}
