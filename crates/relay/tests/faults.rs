//! 台本で起こす失敗。

mod common;

use std::fs;
use std::io::Write;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::*;
use contract_check::Exchange;
use serde_json::{Value, json};

const A: &str = "01QAP8QZ005JY9NP39HYAA8SAG";
const B: &str = "01QAP8QZ005JY9NP39HYAA8SAH";

fn script(stage: &Stage, rows: Value) {
    let path = stage.dir.join("relay/faults.json");
    fs::write(path, json!({"faults": rows}).to_string()).unwrap();
}

fn kbp(stage: &Stage, args: &[&str]) -> Command {
    stage.command(&stage.relay("kbp"), args)
}

fn capture(stage: &Stage, op: &str) -> Command {
    kbp(stage, &["capture", "--op", op])
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn file(stage: &Stage, name: &str) -> String {
    fs::read_to_string(stage.dir.join(name)).unwrap_or_default()
}

fn state(stage: &Stage) -> Value {
    serde_json::from_str(&file(stage, "records/faults-state.json")).unwrap()
}

/// 行の回数の控えの、`used`、`applied`、`missed`。
fn counts(stage: &Stage, name: &str) -> [u64; 3] {
    let row = &state(stage)[name];
    ["used", "applied", "missed"].map(|key| row[key].as_u64().unwrap())
}

/// 標準入力を開いたままで呼ぶ。読み終わりを待つ中継役は、返らない。
fn with_open_stdin(mut command: Command, line: &[u8]) -> Output {
    let mut child = command.stdin(Stdio::piped()).spawn().unwrap();
    let mut pipe = child.stdin.take().unwrap();
    pipe.write_all(line).unwrap();
    until("呼び出しが終わる", || {
        child.try_wait().unwrap().is_some()
    });
    drop(pipe);
    child.wait_with_output().unwrap()
}

fn ends(stage: &Stage) -> Vec<Value> {
    let rows = stage.rows().into_iter();
    rows.filter(|row| row["event"] == "end").collect()
}

fn exit(output: &Output) -> i32 {
    output.status.code().unwrap()
}

fn finish(mut child: Child) -> Output {
    until("呼び出しが終わる", || {
        child.try_wait().unwrap().is_some()
    });
    child.wait_with_output().unwrap()
}

#[test]
fn rows_are_chosen_by_condition_and_count() {
    let stage = Stage::new("choose");
    let refuse = |name: &str, code: &str| json!({"name": name, "product": "kbp", "do": "refuse", "code": code});
    let mut second = refuse("二回目", "busy");
    second["op"] = json!("capture");
    second["nth"] = json!(2);
    let mut word = refuse("語", "internal");
    word["contains"] = json!("xyz");
    word["times"] = json!("all");
    let mut twice = refuse("二回分", "unavailable");
    twice["op"] = json!("capture");
    twice["times"] = json!(2);
    let unused = json!({"name": "使わない", "product": "wmh", "do": "stop_before"});
    script(&stage, json!([second, word, twice, unused]));

    let call = |args: &[&str]| run(kbp(&stage, args), None);
    let calls: [(&[&str], i32, &str); 6] = [
        (&["capture"], 3, "二回分"),
        (&["capture"], 3, "二回目"),
        (&["capture", "a-xyz-b"], 4, "語"),
        (&["capture"], 3, "二回分"),
        (&["capture"], 0, ""),
        (&["capture", "xyz"], 4, "語"),
    ];
    for (args, code, name) in calls {
        let output = call(args);
        assert_eq!(exit(&output), code, "{name}");
        if code != 0 {
            // `--json` がなければ、標準エラーの1行と終了コードだけ。
            assert!(output.stdout.is_empty());
            assert_eq!(text(&output.stderr).lines().count(), 1);
        }
    }
    let fired: Vec<Value> = ends(&stage).iter().map(|e| e["fault"].clone()).collect();
    let expected = calls.map(|(_, _, name)| {
        if name.is_empty() {
            Value::Null
        } else {
            json!(name)
        }
    });
    assert_eq!(fired, expected);
    assert_eq!(
        state(&stage),
        json!({
            "二回目": {"matched": 6, "used": 1, "applied": 1, "missed": 0, "times": 1},
            "語": {"matched": 2, "used": 2, "applied": 2, "missed": 0, "times": "all"},
            "二回分": {"matched": 6, "used": 2, "applied": 2, "missed": 0, "times": 2},
            "使わない": {"matched": 0, "used": 0, "applied": 0, "missed": 0, "times": 1},
        })
    );
}

#[test]
fn script_errors_stop_before_the_real_one() {
    let stage = Stage::new("errors");
    let good = json!({"name": "a", "product": "wmh", "do": "stop_before"});
    let with = |key: &str, value: Value| {
        let mut row = good.clone();
        row[key] = value;
        json!([row])
    };
    let refuse = |product: &str, code: &str, rule: Value| json!([{"name": "a", "product": product, "do": "refuse", "code": code, "rule": rule}]);
    let scripts = [
        with("color", json!("red")),
        with("product", json!("abc")),
        with("op", json!("no such")),
        with("do", json!("explode")),
        with("ms", json!(1)),
        with("name", json!("a/b")),
        with("name", json!("")),
        with("nth", json!(0)),
        with("times", json!(0)),
        with("times", json!("many")),
        json!([good, good]),
        json!([{"product": "wmh", "do": "stop_before"}]),
        refuse("acz", "conflict", Value::Null),
        refuse("wmh", "ok", Value::Null),
        refuse("wmh", "blocked", Value::Null),
        refuse("kbp", "busy", json!("WMH-1")),
        json!([{"name": "a", "product": "wmh", "do": "rewrite_reply"}]),
        json!([{"name": "a", "product": "wmh", "do": "rewrite_reply", "remove": ["data"]}]),
        json!([{"name": "a", "product": "wmh", "do": "rewrite_reply", "sets": {"$.a": 1}}]),
        json!([{"name": "a", "product": "wmh", "do": "rewrite_call"}]),
        json!([{"name": "a", "product": "wmh", "do": "rewrite_call", "args": {"remove": ["for"]}}]),
        json!([{"name": "a", "product": "wmh", "do": "rewrite_call", "env": {"set": {"A": 1}}}]),
        json!([{"name": "a", "product": "wmh", "do": "rewrite_call", "envs": {}}]),
        // 親と子の場所は、順番で結果が変わる。
        json!([{"name": "a", "product": "wmh", "do": "rewrite_reply",
                "set": {"$.data.contract": 1}, "remove": ["$.data"]}]),
        json!([{"name": "a", "product": "wmh", "do": "rewrite_reply",
                "set": {"$.a[*].x": 1, "$.a[0]": 2}}]),
        json!([{"name": "a", "product": "wmh", "do": "rewrite_call",
                "input": {"remove": ["$.a", "$.a"]}}]),
        json!([{"name": "a", "product": "wmh", "do": "rewrite_call",
                "env": {"set": {"WMH_FOR": "ai"}, "remove": ["wmh_for"]}}]),
        json!([{"name": "a", "product": "wmh", "do": "rewrite_call",
                "args": {"remove": ["--input"]}, "input": {"remove": ["$.a"]}}]),
        json!([{"name": "a", "product": "wmh", "do": "rewrite_call",
                "args": {"set": {"--match": "x"}}, "input": {"remove": ["$.a"]}}]),
    ];
    let check = |what: &str| {
        let output = run(stage.wmh(&["echo"]), None);
        assert_eq!(exit(&output), 97, "{what}");
        assert!(output.stdout.is_empty(), "{what}");
        assert!(text(&output.stderr).starts_with("中継役の誤り: "), "{what}");
        assert!(!stage.dir.join("called").exists(), "{what}");
    };
    for rows in scripts {
        let what = rows.to_string();
        script(&stage, rows);
        check(&what);
    }
    // 同じ鍵が二度ある台本は、後の値で読まずに、誤りにする。
    let row = |rest: &str| format!(r#"{{"faults":[{{"name":"a","product":"wmh",{rest}}}]}}"#);
    for raw in [
        "{".to_owned(),
        r#"{"faults":[],"faults":[]}"#.to_owned(),
        row(r#""times":1,"times":2,"do":"stop_before""#),
        row(r#""do":"rewrite_reply","set":{"$.a":1,"$.\u0061":2}"#),
        row(r#""do":"rewrite_reply","set":{"$.a":[{"b":1,"b":2}]}"#),
    ] {
        fs::write(stage.dir.join("relay/faults.json"), &raw).unwrap();
        check(&raw);
    }
    assert!(stage.rows().is_empty());
}

/// 中継役が作る返事が約束に反すると、呼ぶ側を試すことにならない。
#[test]
fn every_refusal_follows_the_contract() {
    let stage = Stage::new("refuse");
    for (product, change) in [("wmh", "goal add"), ("kbp", "capture"), ("acz", "redact")] {
        let ops = fs::read(contracts().join(format!("{product}-io/ops.json"))).unwrap();
        let ops: Value = serde_json::from_slice(&ops).unwrap();
        let mut codes: Vec<String> = Vec::new();
        for list in ops["exit_codes"].as_object().unwrap().values() {
            let list = list.as_array().unwrap().iter();
            codes.extend(list.map(|c| c.as_str().unwrap().to_owned()));
        }
        codes.retain(|c| c != "ok");
        let rows: Vec<Value> = codes
            .iter()
            .map(|code| {
                let rule =
                    (code == "blocked").then(|| format!("{}-2", product.to_ascii_uppercase()));
                json!({"name": code, "product": product, "contains": code, "times": "all",
                       "do": "refuse", "code": code, "rule": rule})
            })
            .collect();
        script(&stage, Value::Array(rows));

        let words = |op: &str, rest: &[&str]| -> Vec<String> {
            let words = op.split(' ').chain(rest.iter().copied());
            words.map(str::to_owned).collect()
        };
        for code in &codes {
            let args = words(change, &[code, "--json", "--space", "s1", "--op", A]);
            let (reply, stderr) = checked(&stage, product, &args);
            assert_eq!(reply["error"]["code"], json!(code));
            assert_eq!((&reply["space"], &reply["op"]), (&json!("s1"), &json!(A)));
            assert_eq!(stderr, format!("op: {A}\n"));
        }
        // 読む操作と、ULIDでない `--op` は、返事に `op` を入れない。
        for args in [
            words("resolve", &["busy", "--json", "--op", A]),
            words(change, &["busy", "--json", "--op=abc"]),
        ] {
            let (reply, stderr) = checked(&stage, product, &args);
            assert_eq!(
                (&reply["op"], &reply["space"]),
                (&Value::Null, &Value::Null)
            );
            assert_eq!(stderr, "");
        }
    }
    assert!(!stage.dir.join("called").exists());
}

/// 中継役を呼び、返事と標準エラーが約束に反していないことを確かめて返す。
fn checked(stage: &Stage, product: &str, args: &[String]) -> (Value, String) {
    let args_of: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = run(stage.command(&stage.relay(product), &args_of), None);
    let contract = contract_check::load(&contracts(), product).unwrap();
    let report = contract
        .check(&Exchange {
            args,
            input: None,
            stdout: &output.stdout,
            stderr: Some(&output.stderr),
            exit: exit(&output),
        })
        .unwrap();
    assert!(report.violations.is_empty(), "{args:?}: {report:?}");
    let reply = serde_json::from_slice(&output.stdout).unwrap();
    (reply, text(&output.stderr))
}

#[test]
fn delay_waits_before_the_call_or_before_the_reply() {
    let stage = Stage::new("delay");
    let row = |name: &str, when: &str| json!({"name": name, "product": "kbp", "do": "delay", "when": when, "ms": 300});
    script(&stage, json!([row("前", "call"), row("後", "reply")]));
    for (op, name) in [(A, "前"), (B, "後")] {
        let started = Instant::now();
        let output = run(capture(&stage, op), None);
        assert!(started.elapsed() >= Duration::from_millis(300), "{name}");
        assert_eq!(exit(&output), 0);
        assert_eq!(text(&output.stdout), format!("accepted {op}\n"));
        assert_eq!(text(&output.stderr), format!("op: {op}\n"));
        let end = ends(&stage).pop().unwrap();
        assert_eq!(end["sent"]["stdout"], end["stdout"]);
        assert_eq!(end["fault"], json!(name));
        assert_eq!(counts(&stage, name), [1, 1, 0]);
    }
}

#[test]
fn stop_before_and_refuse_return_without_reading_stdin() {
    let stage = Stage::new("stop");
    script(
        &stage,
        json!([
            {"name": "止まる", "product": "kbp", "do": "stop_before"},
            {"name": "断る", "product": "kbp", "do": "refuse", "code": "busy"},
        ]),
    );
    for (name, code) in [("止まる", 98), ("断る", 3)] {
        let command = kbp(&stage, &["capture", "--input", "-", "--op", A]);
        let output = with_open_stdin(command, b"");
        assert_eq!(exit(&output), code);
        let end = ends(&stage).pop().unwrap();
        assert_eq!((&end["exit"], &end["stdin"]), (&Value::Null, &Value::Null));
        assert_eq!(end["sent"]["exit"], code);
        assert_eq!(end["fault"], json!(name));
        assert_eq!(counts(&stage, name), [1, 1, 0]);
    }
    assert!(!stage.dir.join("called").exists());
}

#[test]
fn drop_reply_finishes_the_real_one_without_answering() {
    let stage = Stage::new("drop");
    script(
        &stage,
        json!([{"name": "捨てる", "product": "kbp", "do": "drop_reply"}]),
    );
    let output = run(capture(&stage, A), None);
    assert_eq!(exit(&output), 98);
    assert!(output.stdout.is_empty());
    assert_eq!(text(&output.stderr), format!("op: {A}\n"));
    assert_eq!(file(&stage, "accepted.log"), format!("{A}\n"));
    let end = ends(&stage).remove(0);
    assert_eq!(end["exit"], 0);
    assert_eq!(end["stdout"], json!(format!("accepted {A}\n")));
    let sent = json!({"stdout": "", "stderr": format!("op: {A}\n"), "exit": 98});
    assert_eq!(end["sent"], sent);
    assert_eq!(counts(&stage, "捨てる"), [1, 1, 0]);
    // 1回だけの行なので、呼び直しは、返事まで届く。
    let again = run(capture(&stage, A), None);
    assert_eq!(exit(&again), 0);
    assert_eq!(file(&stage, "accepted.log"), format!("{A}\n"));
}

/// 待っている呼び出し。合図のファイルと、その中身。
fn waiting(stage: &Stage) -> Vec<(std::path::PathBuf, Value)> {
    let Ok(folder) = fs::read_dir(stage.dir.join("records/gates")) else {
        return Vec::new();
    };
    folder
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "waiting"))
        .map(|path| {
            let info = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            (path, info)
        })
        .collect()
}

fn release(path: &std::path::Path) {
    fs::write(path.with_extension("go"), "").unwrap();
}

#[test]
fn gates_let_the_real_one_work_in_the_order_released() {
    for (number, order) in [[A, B], [B, A]].into_iter().enumerate() {
        let stage = Stage::new(&format!("order{number}"));
        script(
            &stage,
            json!([{"name": "待つ", "product": "kbp", "do": "gate", "when": "call", "times": 2}]),
        );
        let mut children: Vec<(&str, Child)> = [A, B]
            .into_iter()
            .map(|op| {
                let mut command = kbp(&stage, &["capture", "--op", op, "secret-xyz"]);
                command.env("ACZ_TOKEN", "secret-xyz");
                (op, command.spawn().unwrap())
            })
            .collect();
        until("2件が待つ", || waiting(&stage).len() == 2);
        assert!(!stage.dir.join("called").exists());
        for op in order {
            let (path, info) = waiting(&stage)
                .into_iter()
                .find(|(_, info)| info["args"][2] == op)
                .unwrap();
            assert_eq!(info["args"][3], "[伏せた値]");
            assert_eq!(info["op"], "capture");
            release(&path);
            let index = children.iter().position(|(o, _)| *o == op).unwrap();
            assert_eq!(exit(&finish(children.remove(index).1)), 0);
        }
        assert_eq!(
            file(&stage, "accepted.log"),
            order.map(|op| format!("{op}\n")).concat()
        );
    }
}

#[test]
fn a_reply_gate_holds_the_answer_until_released() {
    let stage = Stage::new("hold");
    script(
        &stage,
        json!([{"name": "返す前", "product": "kbp", "do": "gate", "when": "reply"}]),
    );
    let mut child = capture(&stage, A).spawn().unwrap();
    until("待つ", || waiting(&stage).len() == 1);
    // 本物は終わっていて、呼ぶ側には返事がまだ届いていない。
    assert_eq!(file(&stage, "accepted.log"), format!("{A}\n"));
    assert!(child.try_wait().unwrap().is_none());
    release(&waiting(&stage)[0].0);
    let output = finish(child);
    assert_eq!(text(&output.stdout), format!("accepted {A}\n"));
    assert_eq!(counts(&stage, "返す前"), [1, 1, 0]);
}

#[test]
fn a_gate_nobody_releases_is_a_relay_error() {
    for (when, called) in [("call", false), ("reply", true)] {
        let stage = Stage::new(&format!("limit-{when}"));
        script(
            &stage,
            json!([{"name": "放さない", "product": "kbp", "do": "gate",
                    "when": when, "limit_ms": 50}]),
        );
        let output = run(capture(&stage, A), None);
        assert_eq!(exit(&output), 97);
        assert!(output.stdout.is_empty());
        assert_eq!(stage.dir.join("called").exists(), called);
        let end = ends(&stage).remove(0);
        assert!(end["error"].as_str().unwrap().contains("放さない"));
        let sent = json!({"stdout": "", "stderr": text(&output.stderr), "exit": 97});
        assert_eq!(end["sent"], sent);
        assert!(text(&output.stderr).contains("中継役の誤り: "));
        assert_eq!(text(&output.stderr).starts_with("op: "), called);
        assert_eq!(counts(&stage, "放さない"), [1, 0, 0]);
    }
}

#[test]
fn a_row_is_used_once_by_calls_at_the_same_time() {
    let stage = Stage::new("once");
    script(
        &stage,
        json!([{"name": "一回", "product": "kbp", "do": "stop_before"}]),
    );
    let children: Vec<Child> = (0..8)
        .map(|_| capture(&stage, A).spawn().unwrap())
        .collect();
    let mut exits: Vec<i32> = children.into_iter().map(|c| exit(&finish(c))).collect();
    exits.sort();
    assert_eq!(exits, [0, 0, 0, 0, 0, 0, 0, 98]);
    assert_eq!(
        state(&stage)["一回"],
        json!({"matched": 8, "used": 1, "applied": 1, "missed": 0, "times": 1})
    );
}

fn json_of(stage: &Stage, name: &str) -> Value {
    serde_json::from_str(&file(stage, name)).unwrap()
}

fn kinds(end: &Value) -> Vec<&str> {
    let violations = end["check"]["violations"].as_array().unwrap().iter();
    violations.map(|v| v["kind"].as_str().unwrap()).collect()
}

#[test]
fn version_changes_only_the_versions_in_the_reply() {
    let stage = Stage::new("version");
    script(
        &stage,
        json!([{"name": "古い版", "product": "kbp", "times": "all", "do": "version", "value": "0.8"}]),
    );
    let reply = r#"{"contract":"0.9","data":{"contract":"0.9"},"ok":true}"#;
    fs::write(stage.dir.join("reply.json"), format!("{reply}\n")).unwrap();
    for (op, data) in [("version", "0.8"), ("show", "0.9")] {
        let output = run(kbp(&stage, &[op, "--json"]), None);
        let got: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            (&got["contract"], &got["data"]["contract"]),
            (&json!("0.8"), &json!(data))
        );
        assert!(output.stdout.ends_with(b"\n"));
        // 照合するのは、本物の返事。
        let end = ends(&stage).pop().unwrap();
        assert!(!kinds(&end).contains(&"version"));
        assert_eq!(end["stdout"], json!(format!("{reply}\n")));
        assert_eq!(end["sent"]["stdout"], json!(text(&output.stdout)));
    }
    // 版のない返事は、そのまま渡して、空振りにする。
    fs::write(stage.dir.join("reply.json"), "plain").unwrap();
    let output = run(kbp(&stage, &["show"]), None);
    assert_eq!(text(&output.stdout), "plain");
    let end = ends(&stage).pop().unwrap();
    assert_eq!((&end["missed"], end.get("fault")), (&json!("古い版"), None));
    // 替えても同じ版なら、空振り。
    fs::write(stage.dir.join("reply.json"), r#"{ "contract": "0.8" }"#).unwrap();
    let output = run(kbp(&stage, &["show"]), None);
    assert_eq!(text(&output.stdout), r#"{ "contract": "0.8" }"#);
    assert_eq!(ends(&stage).pop().unwrap()["missed"], "古い版");
    assert_eq!(counts(&stage, "古い版"), [4, 2, 2]);
}

#[test]
fn rewrite_reply_replaces_and_removes_places_in_the_reply() {
    let stage = Stage::new("reply");
    let row = |name: &str, key: &str, value: Value| {
        let mut row = json!({"name": name, "product": "kbp", "do": "rewrite_reply"});
        row[key] = value;
        row
    };
    script(
        &stage,
        json!([
            row(
                "ない場所",
                "set",
                json!({"$.data.items[*].ai": "x", "$.data.none": 1})
            ),
            row("同じ値", "set", json!({"$.ok": true})),
            row("替える", "set", json!({"$.data.items[*].ai": "allow"})),
            // 番号は、消す前のもの。書いた順で結果は変わらない。
            row(
                "消す",
                "remove",
                json!(["$.data.items[0]", "$.data.items[1]"])
            ),
        ]),
    );
    let reply = r#"{"data":{"items":[{"ai":"a"},{"ai":"b"},{"ai":"c"}]},"ok":true}"#;
    fs::write(stage.dir.join("reply.json"), reply).unwrap();
    let call = || {
        let output = run(kbp(&stage, &["show"]), None);
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let original: Value = serde_json::from_str(reply).unwrap();
    // 空振りした行は、下の行を隠さない。
    assert_eq!(call(), original);
    assert_eq!(call(), original);
    let allowed = json!({"ai": "allow"});
    assert_eq!(call()["data"]["items"], json!([allowed, allowed, allowed]));
    assert_eq!(call()["data"]["items"], json!([{"ai": "c"}]));
    assert_eq!(counts(&stage, "ない場所"), [1, 0, 1]);
    assert_eq!(counts(&stage, "同じ値"), [1, 0, 1]);
    assert_eq!(counts(&stage, "替える"), [1, 1, 0]);
    let rows = ends(&stage);
    assert_eq!(rows[0]["missed"], "ない場所");
    assert_eq!(
        (&rows[2]["fault"], &rows[2]["stdout"]),
        (&json!("替える"), &json!(reply))
    );
}

#[test]
fn a_new_operation_id_makes_the_real_one_accept_twice() {
    let rows = json!([{"name": "新しいID", "product": "kbp", "op": "capture", "nth": 2,
                       "do": "rewrite_call", "args": {"set": {"--op": "new"}}}]);
    for (name, lines) in [("same", 1), ("fresh", 2)] {
        let stage = Stage::new(name);
        if name == "fresh" {
            script(&stage, rows.clone());
        }
        for _ in 0..2 {
            let output = run(kbp(&stage, &["capture", "--json", "--op", A]), None);
            assert_eq!(exit(&output), 0);
        }
        let accepted = file(&stage, "accepted.log");
        assert_eq!(accepted.lines().count(), lines, "{name}");
        if name == "same" {
            continue;
        }
        let new = accepted.lines().nth(1).unwrap();
        assert_eq!(new.len(), 26);
        let end = ends(&stage).pop().unwrap();
        assert_eq!(
            end["called"],
            json!({"args": ["capture", "--json", "--op", new]})
        );
        assert_eq!(stage.rows()[2]["args"][3], A);
        // 返事と標準エラーは、本物に渡したIDで照らす。
        assert!(!kinds(&end).contains(&"stderr_op"));
    }
}

#[test]
fn rewrite_call_changes_the_environment_and_arguments() {
    let stage = Stage::new("env");
    let row = |name: &str, edit: Value| {
        let mut row = json!({"name": name, "product": "kbp", "do": "rewrite_call"});
        row.as_object_mut()
            .unwrap()
            .extend(edit.as_object().unwrap().clone());
        row
    };
    let absent = json!({"env": {"remove": ["KBP_NONE"]}, "input": {"remove": ["$.a"]}});
    let same = json!({"env": {"set": {"KBP_FOR": "human"}}, "args": {"set": {"--for": "human"}}});
    script(
        &stage,
        json!([
            row("ない", absent.clone()),
            row("同じ", same),
            row(
                "替える",
                json!({"env": {"set": {"KBP_FOR": "ai", "ACZ_TOKEN": "new-secret"}}})
            ),
            row(
                "消す",
                json!({"env": {"remove": ["KBP_FOR"]}, "args": {"remove": ["--for"]}})
            ),
        ]),
    );
    let call = || {
        let mut command = kbp(&stage, &["capture", "--for", "human", "--op", A]);
        command
            .env("KBP_FOR", "human")
            .env("ACZ_TOKEN", "old-secret");
        assert_eq!(exit(&run(command, None)), 0);
        (json_of(&stage, "seen.json"), ends(&stage).pop().unwrap())
    };
    for name in ["ない", "同じ"] {
        let (seen, end) = call();
        assert_eq!(
            (&seen["for"], &end["missed"]),
            (&json!("human"), &json!(name))
        );
        assert_eq!(end.get("called"), None);
        assert_eq!(counts(&stage, name), [1, 0, 1]);
    }
    let (seen, end) = call();
    assert_eq!(
        (&seen["for"], &seen["token"]),
        (&json!("ai"), &json!("new-secret"))
    );
    let env = json!({"KBP_FOR": "ai", "ACZ_TOKEN": "[伏せた値]"});
    assert_eq!(end["called"], json!({"env": env}));
    let (seen, end) = call();
    assert_eq!(seen["for"], Value::Null);
    assert_eq!(seen["args"], json!(["capture", "--op", A]));
    assert_eq!(end["called"]["env"], json!({"KBP_FOR": null}));
    assert_eq!(counts(&stage, "消す"), [1, 1, 0]);
    let record = file(&stage, "records/calls.jsonl");
    assert!(!record.contains("new-secret") && !record.contains("old-secret"));
    // 始まりの行は、呼ぶ側が渡したもの。
    let mut starts = stage.rows().into_iter().step_by(2);
    assert!(starts.all(|r| r["env"]["KBP_FOR"] == "human"));

    // 引数と環境変数で空振りと分かれば、入力の終わりを待たない。
    script(&stage, json!([row("待たない", absent)]));
    let output = with_open_stdin(kbp(&stage, &["first", "--input", "-"]), b"line\n");
    assert_eq!(text(&output.stdout), "line\n");
    assert_eq!(counts(&stage, "待たない"), [1, 0, 1]);
}

#[test]
fn rewrite_call_changes_the_input_and_keeps_the_callers_violations() {
    let stage = Stage::new("input");
    let row = |name: &str, set: Value| json!({"name": name, "product": "kbp", "do": "rewrite_call", "input": {"set": set}});
    script(
        &stage,
        json!([
            row("壊す", json!({"$.body": 5})),
            row("直す", json!({"$.body": "直した"})),
            row("ファイル", json!({"$.body": "別"})),
            row("ない", json!({"$.none": 1})),
        ]),
    );
    let stdin = ["capture", "--json", "--input", "-"];
    // 台本が壊した入力は、呼ぶ側の誤りにしない。呼ぶ側の誤りは、直して渡しても残る。
    for (before, after, callers) in [
        (r#"{"body":"元"}"#, r#"{"body":5}"#, false),
        (r#"{"body":1}"#, r#"{"body":"直した"}"#, true),
    ] {
        let output = run(kbp(&stage, &stdin), Some(before.as_bytes()));
        assert_eq!(exit(&output), 0);
        assert_eq!(json_of(&stage, "seen.json")["input"], after);
        let end = ends(&stage).pop().unwrap();
        assert_eq!(end["stdin"], before);
        assert_eq!(end["called"], json!({"input": after}));
        assert_eq!(kinds(&end).contains(&"caller_input"), callers, "{before}");
    }

    let original = r#"{"body":"元"}"#;
    fs::write(stage.dir.join("in.json"), original).unwrap();
    run(kbp(&stage, &["capture", "--input", "in.json"]), None);
    let seen = json_of(&stage, "seen.json");
    assert_eq!(seen["input"], r#"{"body":"別"}"#);
    assert!(seen["args"][2].as_str().unwrap().contains("inputs"));
    assert_eq!(file(&stage, "in.json"), original);

    // 替えた入力のファイルは、残さない。
    let left = fs::read_dir(stage.dir.join("records/inputs")).unwrap();
    assert_eq!(left.count(), 0);

    // 替える所がなければ、読み切った入力を、そのまま渡す。
    run(kbp(&stage, &stdin), Some(original.as_bytes()));
    assert_eq!(json_of(&stage, "seen.json")["input"], original);
    assert_eq!(ends(&stage).pop().unwrap()["missed"], "ない");
}
