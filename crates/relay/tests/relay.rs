//! 中継役を一時フォルダに製品の名前で置き、試験用の本物の代わりを呼ぶ。

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;

use common::*;
use serde_json::{Value, json};

/// 呼ぶ側から見て、本物を直接呼んだ場合と同じ。
#[test]
fn passes_everything_through_and_records_it() {
    let stage = Stage::new("through");
    fs::write(stage.dir.join("in.json"), r#"{"title":"ファイルの題"}"#).unwrap();
    let input = b"line\r\n\xff\x00end";
    // `-` だけの語は、ほかの意味もあるので、標準入力を引き継ぐ（`find -` など）。
    let calls: [&[&str]; 3] = [
        &["echo", "空白 と \"引用\" \\", "", "-"],
        &["echo", "--input", "in.json"],
        &["echo", "--match=-"],
    ];
    for args in calls {
        let call = |program: PathBuf| {
            let mut command = stage.command(&program, args);
            command.env("WMH_NOTE", "覚え");
            run(command, Some(input))
        };
        same(&call(stage.relay("wmh")), &call(stage.real("wmh")));
    }
    let rows = stage.rows();
    assert_eq!(rows.len(), 6);
    let (start, end) = (&rows[0], &rows[1]);
    assert_eq!(start["event"], "start");
    assert_eq!(start["product"], "wmh");
    assert_eq!(start["args"], json!(calls[0]));
    assert_eq!(start["env"], json!({"WMH_NOTE": "覚え"}));
    assert!(start["cwd"].as_str().unwrap().contains("through-"));
    assert!(start["at"].as_str().unwrap().ends_with('Z'));
    assert_eq!((start.get("stdin"), &end["stdin"]), (None, &Value::Null));
    assert_eq!(
        (&end["event"], &end["call"]),
        (&json!("end"), &start["call"])
    );
    assert_eq!(end["exit"], 7);
    assert_eq!(end["stderr"], json!({"hex": "fffe20657272"}));
    assert_eq!(end["check"], Value::Null);
    // `--input <ファイル>` は中身を残す。`--match=-` は、読んだ分を終わりの行に残す。
    assert_eq!(rows[2]["input"], r#"{"title":"ファイルの題"}"#);
    assert_eq!(rows[5]["stdin"], json!({"hex": "6c696e650d0aff00656e64"}));
}

#[test]
fn large_input_and_output_do_not_stall() {
    let stage = Stage::new("big");
    let input = vec![b'i'; 10 * 1024 * 1024];
    let output = run(stage.wmh(&["big", "--input", "-"]), Some(&input));
    assert!(output.status.success());
    assert_eq!(output.stdout.len(), 20 * 1024 * 1024);
    assert!(output.stdout[10 * 1024 * 1024..] == input[..]);
    assert_eq!(output.stderr.len(), 10 * 1024 * 1024);
    let rows = stage.rows();
    assert_eq!(rows[1]["stdin"].as_str().unwrap().len(), input.len());
    assert_eq!(rows[1]["stdin_ended"], true);
    assert_eq!(
        rows[1]["stdout"].as_str().unwrap().len(),
        output.stdout.len()
    );
}

#[test]
fn stderr_arrives_before_the_end() {
    let stage = Stage::new("gate");
    let mut child = stage.wmh(&["gate"]).spawn().unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        stderr.read_line(&mut line).unwrap();
        send.send(line).unwrap();
    });
    // 本物は `go` を待っているので、この行は、終わる前に届いている。
    let line = receive.recv_timeout(LIMIT).expect("標準エラーが届かない");
    assert_eq!(line, "op: 01QAP8QZ005JY9NP39HYAA8SAG\n");
    assert_eq!(stage.rows().len(), 1);
    fs::write(stage.dir.join("go"), "").unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.stdout, b"done\n");
}

/// LinuxとmacOSでは、中継役を強制終了しても、本物は止まらない。
#[cfg(windows)]
#[test]
fn killing_the_relay_stops_the_real_one_and_its_child() {
    let locked = |path: &PathBuf| fs::File::open(path).unwrap().try_lock().is_err();
    let stage = Stage::new("kill");
    let mut child = stage.wmh(&["hang"]).stdout(Stdio::null()).spawn().unwrap();
    stage.wait_for("real.ready");
    stage.wait_for("child.ready");
    let locks = ["real.lock", "child.lock"].map(|name| stage.dir.join(name));
    assert!(locks.iter().all(&locked));
    child.kill().unwrap();
    child.wait().unwrap();
    until("本物と子が止まる", || !locks.iter().any(&locked));
    // 途中で止まっても、始まりは残る。
    let rows = stage.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["event"], "start");
}

#[test]
fn a_child_left_behind_survives_a_normal_end() {
    let stage = Stage::new("leave");
    // 呼ぶ側の出力のハンドルも子に渡るので、つながない（つなぐと、子が終わるまで閉じない）。
    let mut command = stage.wmh(&["leave"]);
    command.stdout(Stdio::null()).stderr(Stdio::null());
    assert!(run(command, None).status.success());
    assert_eq!(stage.rows()[1]["stdout"], "left\n");
    fs::write(stage.dir.join("go"), "").unwrap();
    stage.wait_for("survived");
}

#[test]
fn relay_errors_stop_before_calling_the_real_one() {
    let stage = Stage::new("errors");
    let fails = |name: &str, why: &str| {
        let mut command = stage.command(&stage.relay(name), &["echo", "鍵-secret"]);
        command.env("ACZ_TOKEN", "secret");
        let output = run(command, None);
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(97), "{why}: {stderr}");
        assert!(output.stdout.is_empty(), "{why}");
        assert!(stderr.starts_with("中継役の誤り: "), "{why}: {stderr}");
        assert!(stderr.contains(why), "{why}: {stderr}");
        assert!(!stage.dir.join("called").exists(), "{why}");
        // 始まりの行がないので、実行ファイルの隣にだけ残る。
        let left = fs::read_to_string(stage.dir.join("relay/relay-errors.jsonl")).unwrap();
        let row: Value = serde_json::from_str(left.lines().last().unwrap()).unwrap();
        assert_eq!(row["product"], name, "{why}");
        assert_eq!(row["args"], json!(["echo", "鍵-[伏せた値]"]), "{why}");
        assert!(row["error"].as_str().unwrap().contains(why), "{why}: {row}");
        assert!(row["at"].as_str().unwrap().ends_with('Z'), "{why}");
    };
    place(
        Path::new(env!("CARGO_BIN_EXE_relay")),
        &stage.relay("other"),
    );
    fails("other", "名前が");

    let with = |key: &str, value: Value| {
        let mut settings = stage.settings();
        settings[key] = value;
        stage.config(&settings);
    };
    with("real", json!({}));
    fails("wmh", "本物の場所がない");
    with("real", json!({"wmh": "missing"}));
    fails("wmh", "本物がない");
    with("real", json!({"wmh": stage.relay("wmh")}));
    fails("wmh", "中継役自身");
    with("contracts", json!("missing"));
    fails("wmh", "bundle.json");
    stage.config(&stage.settings());
    fs::create_dir_all(stage.dir.join("records")).unwrap();
    fs::write(stage.dir.join("records/calls.lock"), "abc").unwrap();
    fails("wmh", "番号の控え");
    fs::write(stage.dir.join("file"), "").unwrap();
    with("records", json!("../file"));
    fails("wmh", "記録に書けない");
    fs::remove_file(stage.dir.join("relay/relay.json")).unwrap();
    fails("wmh", "設定を読めない");
    let left = fs::read_to_string(stage.dir.join("relay/relay-errors.jsonl")).unwrap();
    assert_eq!(left.lines().count(), 8);

    // 書けなくても、97で終わる。
    fs::remove_file(stage.dir.join("relay/relay-errors.jsonl")).unwrap();
    fs::create_dir(stage.dir.join("relay/relay-errors.jsonl")).unwrap();
    let output = run(stage.wmh(&["echo"]), None);
    assert_eq!(output.status.code(), Some(97));
}

#[test]
fn eight_processes_do_not_break_the_record() {
    let stage = Stage::new("eight");
    let large = vec![b'x'; 1024 * 1024];
    // 続けて呼ぶ。初めの1回は、長い行を書く。
    thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                run(stage.wmh(&["echo", "--match", "-"]), Some(&large));
                for _ in 1..5 {
                    run(stage.wmh(&["echo", "--match", "-"]), Some(b"small"));
                }
            });
        }
    });
    let rows = stage.rows();
    assert_eq!(rows.len(), 80);
    for call in 1..=40 {
        let events: Vec<&Value> = rows
            .iter()
            .filter(|row| row["call"] == call)
            .map(|row| &row["event"])
            .collect();
        assert_eq!(events, ["start", "end"], "call {call}");
    }
}

#[test]
fn secrets_are_hidden_only_in_the_record() {
    let stage = Stage::new("secrets");
    let token = "tok-\"SECRET\"-9f2";
    fs::write(stage.dir.join("ai.jsonl"), "before\n").unwrap();
    // 秘密を、書き方を変えて書いた入力。
    let quoted = r##"{"token":"\u0074ok-\"SECRET\"-9f2","link":"#open=\u0074icket-777"}"##;
    fs::write(stage.dir.join("in.json"), quoted).unwrap();
    let mut command = stage.wmh(&["token", token, "--match", "-", "--input", "in.json"]);
    command
        .env("ACZ_TOKEN", token)
        .env("WMH_OTHER", format!("x{token}y"))
        .env(format!("WMH_{token}"), "1")
        .env("WMH_AI", "@ai.jsonl");
    let output = run(command, Some(quoted.as_bytes()));
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains(token) && stdout.contains("#open=ticket-123"));

    let record = fs::read_to_string(stage.dir.join("records/calls.jsonl")).unwrap();
    assert!(!record.contains("SECRET"), "{record}");
    assert!(!record.contains("ticket-123"), "{record}");
    assert!(!record.contains("icket-777"), "{record}");
    let rows = stage.rows();
    assert_eq!(rows[0]["env"]["ACZ_TOKEN"], "[伏せた値]");
    assert_eq!(rows[0]["env"]["WMH_OTHER"], "x[伏せた値]y");
    assert_eq!(rows[1]["ai_added"], json!(["added [伏せた値]"]));
}

#[test]
fn violations_are_recorded_and_the_reply_is_unchanged() {
    let stage = Stage::new("violation");
    let reply = "\u{feff}{\"contract\":\"0.8\",\"ok\":true}\n";
    fs::write(stage.dir.join("reply.json"), reply).unwrap();
    let output = run(stage.wmh(&["reply", "reply.json", "3", "--json"]), None);
    assert_eq!(output.stdout, reply.as_bytes());
    assert_eq!(output.status.code(), Some(3));
    let found = stage.rows()[1]["check"]["violations"].clone();
    for kind in ["output", "version", "unknown_op", "shape", "exit_code"] {
        let has = found.as_array().unwrap().iter().any(|v| v["kind"] == kind);
        assert!(has, "{kind}: {found}");
    }
}

/// 呼ぶ側が出力を閉じたら、直接呼んだときと同じように、本物の書き込みが失敗する。
#[test]
fn closing_the_output_breaks_the_real_one() {
    let stage = Stage::new("flood");
    let mut child = stage.wmh(&["flood", "--json"]).spawn().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    stdout.read_exact(&mut [0; 10]).unwrap();
    drop(stdout);
    until("中継役が終わる", || {
        child.try_wait().unwrap().is_some()
    });
    assert_eq!(child.wait().unwrap().code(), Some(9));
    assert!(stage.dir.join("broken").exists());
    // 途中で切れた返事は、製品の誤りにしない。引数から出る違反は残る。
    let end = stage.rows().remove(1);
    assert_eq!(end["stdout_closed"], true);
    let violations = end["check"]["violations"].as_array().unwrap();
    let kinds: Vec<&Value> = violations.iter().map(|v| &v["kind"]).collect();
    assert_eq!(kinds, [&json!("unknown_op")]);
}

/// 標準入力の終わりを待たずに本物を呼び、本物が先に終われば返る。
#[test]
fn stdin_flows_without_waiting_for_its_end() {
    let stage = Stage::new("first");
    let mut command = stage.wmh(&["first", "--input", "-"]);
    let mut child = command.stdin(Stdio::piped()).spawn().unwrap();
    // 閉じないまま持つ。
    let mut pipe = child.stdin.take().unwrap();
    pipe.write_all(b"a\n").unwrap();
    until("中継役が終わる", || {
        child.try_wait().unwrap().is_some()
    });
    assert_eq!(child.wait_with_output().unwrap().stdout, b"a\n");
    let end = &stage.rows()[1];
    assert_eq!(
        (&end["stdin"], &end["stdin_ended"]),
        (&json!("a\n"), &json!(false))
    );
}

#[test]
fn a_recreated_value_file_keeps_every_line() {
    let stage = Stage::new("rewrite");
    fs::write(stage.dir.join("ai.jsonl"), "old\n").unwrap();
    let mut command = stage.wmh(&["rewrite"]);
    command.env("WMH_AI", "@ai.jsonl");
    run(command, None);
    let end = &stage.rows()[1];
    assert_eq!(end["ai_added"], json!(["new 1", "new 2"]));
    assert_eq!(end["ai_recreated"], true);
}

#[test]
fn an_unreadable_input_file_is_the_callers_violation() {
    let stage = Stage::new("unreadable");
    fs::write(stage.dir.join("reply.json"), "{}").unwrap();
    let args = [
        "reply",
        "reply.json",
        "1",
        "--json",
        "--input",
        "missing.json",
    ];
    run(stage.wmh(&args), None);
    let found = stage.rows()[1]["check"]["violations"].clone();
    let caller = |v: &Value| v["kind"] == "caller_input";
    assert!(found.as_array().unwrap().iter().any(caller), "{found}");
}

/// 例を返す代役を本物にして、直接呼んだ場合と比べる。
#[test]
fn the_stand_in_gives_the_same_reply_through_the_relay() {
    let target = built().parent().unwrap().to_owned();
    let status = Command::new(env!("CARGO"))
        .args(["build", "--workspace", "--bin", "stand-in", "--target-dir"])
        .arg(&target)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .status()
        .unwrap();
    assert!(status.success());
    let stage = Stage::new("stand-in");
    fs::remove_file(stage.real("wmh")).unwrap();
    place(&exe(&built(), "stand-in"), &stage.real("wmh"));
    let toml = format!(
        "contracts = '{}'\nlog = 'stand-in.jsonl'\n\
         [[wmh.always]]\nop = 'task add'\nexample = 'task-add.draft'\n",
        contracts().display()
    );
    fs::write(stage.dir.join("real/stand-in.toml"), toml).unwrap();

    let example = contracts().join("wmh-io/examples/task-add.draft.json");
    let example: Value = serde_json::from_slice(&fs::read(example).unwrap()).unwrap();
    let args: Vec<&str> = example["argv"].as_array().unwrap()[1..]
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    let input = example["input"].to_string();
    let call = |program: PathBuf| run(stage.command(&program, &args), Some(input.as_bytes()));
    let through = call(stage.relay("wmh"));
    same(&through, &call(stage.real("wmh")));
    assert!(through.status.success());
    let check = stage.rows()[1]["check"].clone();
    assert_eq!(check, json!({"op": "task add", "violations": []}));
}
