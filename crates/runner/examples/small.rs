//! 進行役の試験で、製品の代わりをする小さな製品。投入を保存し、同じ操作IDの送り直しでは増やさない。
//!
//! 実行ファイルの隣の `mode.json` で、わざと悪くする。
//!
//! | 項目 | 内容 |
//! |---|---|
//! | `contract` | 名乗る約束の版（必ず書く） |
//! | `again` | 真なら、同じ操作IDでも増やす（守りを外した版） |
//! | `hang` | 返らなくなる操作 |
//! | `break` | 約束にない形で返す操作 |
//! | `leave` | 子を残して終わる操作 |
//! | `title` | `links` の題 |
//! | `more` | 真なら、`links` に続きがあると返す |
//! | `count` | 呼ばれた回数を数えるファイル。`links` の題に回数を入れる |
//! | `call` | 投入の前に呼ぶ、ほかの製品と引数 |

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio, exit};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let op = args.first().map_or("", String::as_str);
    let exe = env::current_exe().unwrap();
    let text = fs::read_to_string(exe.with_file_name("mode.json")).unwrap_or("{}".into());
    let mode: Value = serde_json::from_str(&text).unwrap();
    if op == "sleep" || mode["hang"] == op {
        sleep();
    }
    if mode["leave"] == op {
        child();
    }
    let data = match op {
        "exit" => exit(args[1].parse().unwrap()),
        "serve" => {
            child();
            fs::write(root().join("serve.ready"), "").unwrap();
            sleep()
        }
        "version" => {
            json!({"product": "0.0.1", "contract": mode["contract"], "schema": 1})
        }
        "capture" => capture(&args, &mode),
        "links" => links(&args[1], &mode),
        _ => exit(2),
    };
    let mut reply = json!({
        "contract": mode["contract"],
        "ok": true,
        "space": option(&args, "--space"),
        "op": option(&args, "--op"),
        "data": data,
        "warnings": [],
        "more": {"limited": 0, "withheld": 0, "next": null},
    });
    if op == "links" && mode["more"] == true {
        reply["more"]["limited"] = json!(1);
    }
    if mode["break"] == op {
        reply["data"] = json!({});
    }
    println!("{reply}");
}

fn sleep() -> ! {
    loop {
        thread::sleep(Duration::from_secs(60));
    }
}

/// 止めない限り残る子。待たずに残すのが目的。
#[allow(clippy::zombie_processes)]
fn child() {
    let mut command = Command::new(env::current_exe().unwrap());
    let command = command.arg("sleep").stdin(Stdio::null());
    command.stdout(Stdio::null()).stderr(Stdio::null());
    command.spawn().unwrap();
}

fn root() -> PathBuf {
    PathBuf::from(env::var_os("KBP_DATA").unwrap())
}

fn option<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let place = args.iter().position(|arg| arg == name)?;
    args.get(place + 1).map(String::as_str)
}

/// `@<ファイル>` なら、操作のたびに読む。
fn source() -> Value {
    let given = env::var("KBP_SOURCE").unwrap_or_default();
    match given.strip_prefix('@') {
        Some(path) => fs::read_to_string(path).unwrap().trim().into(),
        None => given.into(),
    }
}

fn saved() -> Vec<Value> {
    let text = fs::read_to_string(root().join("small.jsonl")).unwrap_or_default();
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn capture(args: &[String], mode: &Value) -> Value {
    if let Some(call) = mode["call"].as_array() {
        let words: Vec<&str> = call.iter().filter_map(Value::as_str).collect();
        let mut command = Command::new(words[0]);
        command.args(&words[1..]).stdin(Stdio::null());
        // 失敗しても、自分の仕事は続ける。
        let _ = command.output();
    }
    let op = option(args, "--op").unwrap();
    eprintln!("op: {op}");
    let input = fs::read_to_string(option(args, "--input").unwrap()).unwrap();
    let input: Value = serde_json::from_str(&input).unwrap();

    let lock = File::create(root().join("small.lock")).unwrap();
    lock.lock().unwrap();
    let known = saved().into_iter().find(|entry| entry["op"] == op);
    let entry = known.filter(|_| mode["again"] != true).unwrap_or_else(|| {
        let id = runner::ulid::new();
        let entry = json!({"ref": format!("kbp:entry/{id}"), "op": op,
                           "body": input["body"], "source": source()});
        let mut options = OpenOptions::new();
        let file = options.create(true).append(true);
        let mut file = file.open(root().join("small.jsonl")).unwrap();
        writeln!(file, "{entry}").unwrap();
        entry
    });
    json!({"items": [{"ref": entry["ref"], "state": "unhandled", "version": null, "rev": 1,
                      "made": true, "ai": {"all": "allow", "except": {}}}]})
}

fn links(asked: &str, mode: &Value) -> Value {
    let mut title = mode["title"].as_str().unwrap_or("架空の気づき").to_owned();
    if let Some(path) = mode["count"].as_str() {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        file.write_all(b".").unwrap();
        title = format!("{}回目", file.metadata().unwrap().len());
    }
    let mine = saved().into_iter().filter(|entry| entry["source"] == asked);
    let items: Vec<Value> = mine
        .map(|entry| {
            json!({"ref": entry["ref"], "role": "source", "title": title, "state": "unhandled",
                   "to": asked, "match": "overlap", "other_version": false, "impact": null,
                   "excerpt_bytes": 0, "ai": {"all": "allow", "except": {}}})
        })
        .collect();
    json!({"results": [{"ref": asked, "items": items, "restricted": []}]})
}
