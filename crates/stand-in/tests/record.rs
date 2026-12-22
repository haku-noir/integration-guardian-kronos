//! 記録。同時の呼び出し、途中で止まった行、トークンの伏せ字。

mod common;

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::thread;
use std::time::Duration;

use common::*;
use serde_json::{Value, json};

/// 段ごとに `message` の違う失敗を返す台本。
fn numbered(count: usize) -> String {
    (1..=count)
        .map(|i| {
            format!("[[kbp.steps]]\nop = \"search\"\nfail = \"busy\"\nmessage = \"step-{i}\"\n")
        })
        .collect()
}

const SEARCH: [&str; 3] = ["search", "x", "--json"];

#[test]
fn twenty_processes_use_each_step_once() {
    let stage = Stage::with_script("parallel", &numbered(20));
    let children: Vec<_> = (0..20)
        .map(|_| stage.command("kbp", &SEARCH).spawn().unwrap())
        .collect();
    let messages: BTreeSet<String> = children
        .into_iter()
        .map(|child| {
            let output = child.wait_with_output().unwrap();
            assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
            reply(&output)["error"]["message"].to_string()
        })
        .collect();
    assert_eq!(messages.len(), 20);

    let rows = stage.rows();
    let column =
        |key: &str| -> BTreeSet<u64> { rows.iter().map(|r| r[key].as_u64().unwrap()).collect() };
    assert_eq!(rows.len(), 20);
    assert_eq!(column("seq"), (1..=20).collect());
    assert_eq!(column("step"), (1..=20).collect());
}

/// 鍵を外すと、待たずに終わるので不合格になる。
#[test]
fn calls_wait_while_another_process_holds_the_lock() {
    let stage = Stage::with_script("lock", &numbered(5));
    // 初めて起動するときの遅れを、待ちと取り違えないようにする。
    assert_eq!(stage.call("kbp", &SEARCH).status.code(), Some(3));
    let lock = File::options()
        .write(true)
        .open(stage.dir.join("calls.jsonl.lock"))
        .unwrap();
    lock.lock().unwrap();
    let mut children: Vec<_> = (0..4)
        .map(|_| stage.command("kbp", &SEARCH).spawn().unwrap())
        .collect();
    thread::sleep(Duration::from_secs(2));
    for child in &mut children {
        assert_eq!(child.try_wait().unwrap(), None);
    }
    assert_eq!(stage.rows().len(), 1);
    lock.unlock().unwrap();
    for child in children {
        assert_eq!(child.wait_with_output().unwrap().status.code(), Some(3));
    }
    assert_eq!(stage.rows().len(), 5);
}

#[test]
fn next_call_works_after_a_row_was_cut_off() {
    // 途中までの行と、改行だけが足りない行。
    let tails = [
        "{\"product\":\"kbp\",\"st",
        "{\"product\":\"kbp\",\"step\":2,\"seq\":2}",
    ];
    for (i, tail) in tails.iter().enumerate() {
        let stage = Stage::with_script(&format!("cut-{i}"), &numbered(3));
        stage.call("kbp", &SEARCH);
        let mut log = fs::read_to_string(stage.log()).unwrap();
        log.push_str(tail);
        fs::write(stage.log(), log).unwrap();

        let output = stage.call("kbp", &SEARCH);
        assert_eq!(reply(&output)["error"]["message"], "step-2");
        let rows = stage.rows();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1]["seq"], 2);
        assert_eq!(rows[1]["step"], 2);
    }
}

#[test]
fn token_never_appears_in_the_record() {
    // JSONで書き方の変わる文字を含む、架空の値。
    let token = "fake-token\"\\9f3a";
    let escaped = json!(token).to_string();
    let escaped = &escaped[1..escaped.len() - 1];
    let script = "[[acz.steps]]\nop = \"redact\"\nexample = \"redact.ok\"\n";
    let stage = Stage::with_script("token", script);

    let joined = format!("--reason={token}");
    let mut command = stage.command("acz", &["redact", "--match", "-", &joined, "--json"]);
    command
        .env("ACZ_TOKEN", token)
        .env("ACZ_NOTE", format!("前{token}後"));
    let output = run_with_input(command, &format!("消す {token}"));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));

    // 誤りの言葉に引数が入る場合も伏せる。
    let output = stage
        .command("acz", &["changes", token, "--json"])
        .env("ACZ_TOKEN", token)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(70));
    assert!(!text(&output.stderr).contains(token));

    let log = fs::read_to_string(stage.log()).unwrap();
    assert!(!log.contains(token) && !log.contains(escaped), "{log}");
    let rows = stage.rows();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["env"]["ACZ_TOKEN"], "[伏せた値]");
    assert_eq!(rows[0]["env"]["ACZ_NOTE"], "前[伏せた値]後");
    assert_eq!(rows[0]["stdin"], "消す [伏せた値]");
    assert_eq!(rows[0]["args"][3], json!("--reason=[伏せた値]"));
    assert!(matches!(&rows[1]["stand_in_error"], Value::String(_)));
}
