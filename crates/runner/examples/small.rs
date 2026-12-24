//! 進行役の試験で、`wmh` と `kbp` の代わりをする小さな製品。投入を保存し、同じ操作IDの送り直しでは増やさない。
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
//! | `child` | 残す子の実行ファイルの名前（書かなければ、自分と同じもの） |
//! | `title` | `links` の題 |
//! | `more` | 真なら、`links` に続きがあると返す |
//! | `call` | 投入の前に呼ぶ、ほかの製品と引数 |
//! | `probe` | 間違って合格になりやすい、込み入った悪さ（`probe` を見る所に、1つずつ説明がある） |

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio, exit};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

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
        child(&mode);
    }
    let probe = mode["probe"].as_str().unwrap_or_default();
    // 場所の名前は `<シナリオ>-<with か sans>-<順番>-<何回目>`。
    let place = root().to_string_lossy().into_owned();
    let (second, without) = (place.contains("-1-2"), place.contains("-sans-"));
    if op == "capture" && saved().is_empty() {
        match probe {
            // 守りを外した流れだけ、初めの投入の中で、ほかの製品を呼ぶ。
            "prep" if without => inner("main"),
            // 2回目だけ、余分に呼ぶ。
            "good" if second => inner("main"),
            // 2回目だけ、違う領域を尋ねる。
            "nested" => inner(if second { "other" } else { "main" }),
            _ => {}
        }
    }
    // 2回目だけ、会話の値を厳しくする。
    if op == "capture" && second && probe == "ai" {
        let path = env::var("KBP_AI").unwrap();
        let mut file = OpenOptions::new().append(true).open(&path[1..]).unwrap();
        writeln!(file, r#"{{"ai":{{"all":"deny","except":{{}}}}}}"#).unwrap();
    }
    let data = match op {
        "exit" => exit(args[1].parse().unwrap()),
        // 標準入力の長さを、終了コードで返す。
        "stdin" => exit(io::copy(&mut io::stdin(), &mut io::sink()).unwrap() as i32),
        "serve" => {
            child(&mode);
            fs::write(root().join("serve.ready"), "").unwrap();
            sleep()
        }
        "version" => {
            json!({"product": "0.0.1", "contract": mode["contract"], "schema": 1,
                   // 本物と取り違えて使われないための印。
                   "test_product": true})
        }
        "capture" => capture(&args, &mode),
        "init" | "actor" => {
            eprintln!("op: {}", option(&args, "--op").unwrap());
            let input = fs::read_to_string(option(&args, "--input").unwrap()).unwrap();
            let input: Value = serde_json::from_str(&input).unwrap();
            let actor = json!(format!("wmh:actor/{}", runner::ulid::new()));
            let admin = input.get("admin").unwrap_or(&actor);
            json!({"data_root": root(), "settings": "created", "admin": admin,
                   "items": [{"ref": actor, "state": "active", "version": null, "rev": 1,
                              "made": true}]})
        }
        "links" => links(&args[1], &mode),
        "export" => export(&args, probe),
        "resolve" | "show" => items(&args[1..], probe, op == "resolve"),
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
    // 2件目を保存した後に、断る。
    if op == "capture" && probe == "busy" && saved().len() == 2 {
        reply = json!({"contract": mode["contract"], "ok": false, "space": reply["space"],
                       "op": reply["op"], "error": {"code": "busy", "message": "混雑",
                       "rule": null, "refs": [], "missing": [], "next": []}});
        println!("{reply}");
        exit(3);
    }
    let mut more = Vec::new();
    let items = reply.pointer_mut("/data/results/0/items");
    for item in items.and_then(Value::as_array_mut).into_iter().flatten() {
        let day = if second { 2 } else { 1 };
        let id = item["ref"].as_str().unwrap()["kbp:entry/".len()..].to_owned();
        let title = match probe {
            // 一覧が、ない参照を示す。
            "wrongref" => {
                item["ref"] = new_ref();
                continue;
            }
            // 2回目だけ、題の空白と期限が違う。
            "title" => format!("[1,{}2] 期限 2030-01-0{day}T00:00:00.000Z", " ".repeat(day)),
            // 毎回変わってよいもの：IDを挟んだ題と、作業フォルダ。
            "good" => {
                let folder = env::current_dir().unwrap();
                more.push(json!({"code": "x", "message": folder, "ref": item["ref"]}));
                format!("投入{id}です")
            }
            _ => continue,
        };
        item["title"] = json!(title);
    }
    if !more.is_empty() {
        reply["warnings"] = json!(more);
    }
    println!("{reply}");
}

fn inner(space: &str) {
    let mut command = Command::new("wmh");
    command.args(["version", "--space", space, "--json"]);
    assert!(command.output().unwrap().status.success());
}

fn sleep() -> ! {
    loop {
        thread::sleep(Duration::from_secs(60));
    }
}

/// 止めない限り残る子。待たずに残すのが目的。
#[allow(clippy::zombie_processes)]
fn child(mode: &Value) {
    let mut exe = env::current_exe().unwrap();
    if let Some(name) = mode["child"].as_str() {
        exe.set_file_name(name);
    }
    let mut command = Command::new(exe);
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

fn save(entry: &Value) {
    let mut options = OpenOptions::new();
    let file = options.create(true).append(true);
    let mut file = file.open(root().join("small.jsonl")).unwrap();
    writeln!(file, "{entry}").unwrap();
}

/// 保存したもの全部を、書き出す。
fn export(args: &[String], probe: &str) -> Value {
    eprintln!("op: {}", option(args, "--op").unwrap());
    let input = fs::read_to_string(option(args, "--input").unwrap()).unwrap();
    let to = serde_json::from_str::<Value>(&input).unwrap()["to"].clone();
    let mut text = lines(&saved());
    // 正しいJSONだが、本文をすべて `\uXXXX` で書く。
    for entry in saved().iter().filter(|_| probe == "good") {
        let body = entry["body"].as_str().unwrap();
        let escaped = body.chars().map(|c| format!("\\u{:04x}", c as u32));
        text = text.replace(body, &escaped.collect::<String>());
    }
    // 本物と同じように、もうあるファイルには書かない。
    let mut file = File::create_new(to.as_str().unwrap()).unwrap();
    file.write_all(text.as_bytes()).unwrap();
    let sum = Sha256::digest(&text);
    let sum: String = sum.iter().map(|byte| format!("{byte:02x}")).collect();
    json!({"place": to, "at": "2030-04-01T10:40:00.000Z", "schema": 1,
           "objects": saved().len(), "bytes": text.len(), "sha256": sum})
}

/// `resolve` と `show`。知らない参照は `not_found`。
fn items(args: &[String], probe: &str, resolving: bool) -> Value {
    let asked = args.iter().take_while(|arg| !arg.starts_with("--"));
    let mut saved = saved();
    // 発端の欠けた投入を、`show` では開けるのに、`resolve` では「ない」と答える。
    saved.retain(|entry| !(resolving && probe == "unindexed" && entry["source"].is_null()));
    let item = |asked: &String| {
        let Some(entry) = saved.iter().find(|entry| entry["ref"] == **asked) else {
            return json!({"ref": asked, "status": "not_found"});
        };
        let at = "2030-04-01T10:31:00.000Z";
        json!({
            "ref": asked, "status": "ok", "title": "架空", "summary": null, "state": "unhandled",
            "version": null, "current_version": null, "changed": false, "rev": 1,
            "replaced_by": null, "updated_at": at, "external": "none",
            "ai": {"all": "allow", "except": {}},
            "detail": {
                // `source` では、発端だけが `links` と違う。
                "source": if probe == "source" { &Value::Null } else { &entry["source"] },
                "body": entry["body"], "refs": [], "created_at": at, "used_in": null,
                "created_by": "wmh:actor/01QAP36BD0GTZ9MNBP5MRPMC16", "dropped_reason": null,
            },
        })
    };
    let mut items: Vec<Value> = asked.map(item).collect();
    // 返す順番は、約束で決まっていない。
    if probe == "good" {
        items.reverse();
    }
    json!({ "items": items })
}

fn new_ref() -> Value {
    json!(format!("kbp:entry/{}", runner::ulid::new()))
}

fn lines(entries: &[Value]) -> String {
    entries.iter().map(|entry| format!("{entry}\n")).collect()
}

/// 発端の欠けた、同じ中身の投入を足す。
fn save_orphan(entry: &Value) {
    let mut extra = entry.clone();
    extra["ref"] = new_ref();
    extra["source"] = Value::Null;
    save(&extra);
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
    // 返事は初めと同じだが、2件目を残す。`orphan` は、その本文も壊す。
    match (mode["probe"].as_str(), &known) {
        (Some("unindexed"), Some(entry)) => save_orphan(entry),
        (Some("orphan"), Some(entry)) => {
            let mut broken = entry.clone();
            broken["body"] = json!("壊れた本文");
            save_orphan(&broken);
        }
        _ => {}
    }
    // 送り直しで本文を書き換えるか、別の操作IDの投入で、初めの投入の参照を替える。
    let mut all = saved();
    match mode["probe"].as_str() {
        Some("body") if known.is_some() => {
            all[0]["body"] = json!(format!("{} 改変", all[0]["body"]))
        }
        Some("lost") if known.is_none() && !all.is_empty() => all[0]["ref"] = new_ref(),
        _ => {}
    }
    fs::write(root().join("small.jsonl"), lines(&all)).unwrap();
    let entry = known.filter(|_| mode["again"] != true).unwrap_or_else(|| {
        let id = runner::ulid::new();
        let mut entry = json!({"ref": format!("kbp:entry/{id}"), "op": op,
                               "body": input["body"], "source": source()});
        // 別の操作IDで増えた投入だけ、本文が違う。
        if mode["probe"] == "bad_b" && !all.is_empty() {
            entry["body"] = json!(format!("{} 改変", input["body"]));
        }
        save(&entry);
        if mode["probe"] == "double" {
            save_orphan(&entry);
        }
        entry
    });
    json!({"items": [{"ref": entry["ref"], "state": "unhandled", "version": null, "rev": 1,
                      "made": true, "ai": {"all": "allow", "except": {}}}]})
}

fn links(asked: &str, mode: &Value) -> Value {
    let title = mode["title"].as_str().unwrap_or("架空の気づき");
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
