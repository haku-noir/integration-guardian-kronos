//! 進行役の入口。

use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::exit;
use std::thread;

use runner::report::Report;
use runner::settings::Settings;
use runner::{crowd, gate, init, process, scenarios, suite, ulid};
use serde_json::json;

const USAGE: &str = "使い方:
  runner run --settings <設定> --out <結果のフォルダ> [--only <番号>]... [--jobs <同時に流す数>]
  runner race-init --settings <設定> --out <結果のフォルダ> [--times <回数>]
  runner crowd --settings <設定> --out <結果のフォルダ> [--times <回数>]
  runner list";
/// 使い方の誤りも、何も確かめていないので、無効と同じにする。
const INVALID: i32 = 2;

fn main() {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    // `git` の名前で置かれたものは、門として働く。
    if let Some(code) = gate::enter(&args) {
        exit(code);
    }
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
        "run" => run(rest, ""),
        "race-init" => run(rest, "race"),
        "crowd" => run(rest, "crowd"),
        _ => Err(USAGE.to_owned()),
    };
    exit(result.unwrap_or_else(|message| {
        eprintln!("{message}");
        INVALID
    }));
}

/// `repeat` が `race` か `crowd` なら、シナリオではなく、同時の `init` か、10人の同時の操作を繰り返す。
fn run(args: &[OsString], repeat: &str) -> Result<i32, String> {
    let racing = !repeat.is_empty();
    let mut times = if repeat == "crowd" { 5 } else { 20 };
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
            "--times" if racing => times = text.parse().map_err(|_| USAGE.to_owned())?,
            _ if racing => return Err(USAGE.to_owned()),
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
    if ["result.json", "passed.json", "race.json", "crowd.json"]
        .iter()
        .any(|name| out.join(name).exists())
    {
        return Err("結果のフォルダに、前の結果がある".into());
    }
    let settings = Settings::load(&settings)?;
    if racing {
        return race(&settings, &out, repeat, times);
    }
    let report = suite::run(&settings, &chosen, jobs);
    print!("{}", report.table(whole));
    report.write(&out, whole)?;
    Ok(report.exit())
}

/// 結果は `race.json` か `crowd.json` だけに書く。守りを外した流れがないので、合格の記録には入れない。
fn race(settings: &Settings, out: &Path, name: &str, times: usize) -> Result<i32, String> {
    let id = ulid::new();
    let mut report = Report::new(settings, &id);
    let (outcome, told) = match name {
        "crowd" => crowd::crowd(settings, &id, times),
        _ => init::race(settings, &id, times),
    };
    settings.unchanged()?;
    report.stop(outcome, Vec::new());
    let mut used = init::PAIR
        .iter()
        .filter_map(|name| settings.products.get(name));
    report.stand_in = used.any(|product| product.stand_in);
    let of = |key: &str| report.body[key].clone();
    let body = json!({"outcome": of("outcome"), "stand_in": report.stand_in, name: told,
                      "products": of("products"), "igk": of("igk"), "contracts": of("contracts"),
                      "started_at": of("started_at"), "ended_at": of("ended_at")});
    println!("{name}: {:#}", json!({"outcome": outcome, name: told}));
    fs::write(out.join(format!("{name}.json")), format!("{body:#}\n"))
        .map_err(|e| format!("結果を書けない: {e}"))?;
    Ok(report.exit())
}
