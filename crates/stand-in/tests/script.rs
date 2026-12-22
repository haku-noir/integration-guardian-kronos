//! 台本の順番、順番を問わない返事、失敗の返事、会話の値のファイル。

mod common;

use std::fs;

use common::*;
use serde_json::{Value, json};

const ULID: &str = "01QAP8QZ00HY0NMCMPF4940VCD";

#[test]
fn steps_are_used_in_order_and_counted_per_product() {
    let stage = Stage::with_script(
        "order",
        r#"
[[kbp.steps]]
op = "capture"
contains = "--input"
fail = "busy"

[[kbp.steps]]
op = "capture"
example = "capture.ok"

[[wmh.steps]]
op = "backup list"
example = "backup-list.ok"
"#,
    );
    let capture = ["capture", "--input=x.json", "--op", ULID, "--json"];

    let first = stage.call("kbp", &capture);
    assert_eq!(first.status.code(), Some(3));
    assert_eq!(reply(&first)["error"]["code"], "busy");

    let other = stage.call("wmh", &["backup", "list", "--json"]);
    assert_eq!(reply(&other), example("wmh", "backup-list.ok")["stdout"]);

    let second = stage.call("kbp", &capture);
    assert_eq!(second.status.code(), Some(0));
    assert_eq!(reply(&second)["ok"], true);

    let steps: Vec<Value> = stage.rows().iter().map(|r| r["step"].clone()).collect();
    assert_eq!(steps, [json!(1), json!(1), json!(2)]);
}

#[test]
fn always_answers_any_number_of_times_without_using_steps() {
    let stage = Stage::with_script(
        "always",
        r#"
[[kbp.always]]
op = "open"
contains = "codex"
example = "open.level4-codex"

[[kbp.always]]
op = "open"
example = "open.level1"

[[kbp.steps]]
op = "match"
example = "match.empty"
"#,
    );
    let open = |word| reply(&stage.call("kbp", &["open", word, "--json"]));
    let plain = &example("kbp", "open.level1")["stdout"];
    let codex = &example("kbp", "open.level4-codex")["stdout"];

    assert_eq!(open("a"), *plain);
    assert_eq!(open("codex"), *codex);
    let step = stage.call("kbp", &["match", "--json"]);
    assert_eq!(reply(&step), example("kbp", "match.empty")["stdout"]);
    assert_eq!(open("a"), *plain);

    let steps: Vec<Value> = stage.rows().iter().map(|r| r["step"].clone()).collect();
    assert_eq!(steps, [Value::Null, Value::Null, json!(1), Value::Null]);
}

fn keys(value: &Value) -> Vec<String> {
    let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    keys
}

#[test]
fn failures_are_built_for_every_code_of_each_product() {
    for product in ["wmh", "kbp", "acz"] {
        let ops = read_json(&contracts().join(format!("{product}-io/ops.json")));
        let change = if product == "acz" { "redact" } else { "review" };
        // 本物の失敗の例と、同じ項目を持つ。
        let model = examples(product)
            .into_iter()
            .map(|(_, e)| e["stdout"].clone())
            .find(|s| s["ok"] == false)
            .unwrap();
        let codes: Vec<(i64, String)> = ops["exit_codes"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(exit, _)| *exit != "0")
            .flat_map(|(exit, codes)| {
                codes
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|c| (exit.parse().unwrap(), c.as_str().unwrap().to_owned()))
            })
            .collect();
        let script: String = codes
            .iter()
            .map(|(_, code)| {
                format!(
                    "[[{product}.steps]]\nop = \"{change}\"\nfail = \"{code}\"\n\
                     [[{product}.steps]]\nop = \"resolve\"\nfail = \"{code}\"\n"
                )
            })
            .collect();
        let stage = Stage::with_script(&format!("failures-{product}"), &script);
        for (exit, code) in &codes {
            let output = stage.call(
                product,
                &[change, "--op", ULID, "--space", "other", "--json"],
            );
            let body = reply(&output);
            assert_eq!(output.status.code(), Some(*exit as i32), "{product} {code}");
            assert_eq!(text(&output.stderr), op_stderr(ULID));
            assert_eq!(keys(&body), keys(&model));
            assert_eq!(keys(&body["error"]), keys(&model["error"]));
            assert_eq!(body["contract"], ops["contract"]);
            assert_eq!(body["ok"], false);
            assert_eq!(body["space"], "other");
            assert_eq!(body["op"], ULID);
            assert_eq!(body["error"]["code"], code.as_str());
            assert_eq!(body["error"]["rule"], Value::Null);

            let output = stage.call(product, &["resolve", "x", "--json"]);
            let body = reply(&output);
            assert_eq!(output.status.code(), Some(*exit as i32), "{product} {code}");
            assert_eq!(text(&output.stderr), "");
            assert_eq!(body["op"], Value::Null);
            assert_eq!(body["space"], "main");
        }
    }
}

#[test]
fn failure_carries_rule_and_message() {
    let stage = Stage::with_script(
        "rule",
        "[[wmh.steps]]\nop = \"task accept\"\nfail = \"blocked\"\n\
         rule = \"WMH-2\"\nmessage = \"実行中の試行がある\"\n",
    );
    let output = stage.call("wmh", &["task", "accept", "wmh:task/x", "--json"]);
    let body = reply(&output);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(body["error"]["rule"], "WMH-2");
    assert_eq!(body["error"]["message"], "実行中の試行がある");
    // `--op` がなくても、操作IDは出る。
    let op = body["op"].as_str().unwrap();
    assert_eq!(text(&output.stderr), op_stderr(op));
}

#[test]
fn change_op_returns_the_given_operation_id() {
    let step = "[[kbp.steps]]\nop = \"capture\"\nexample = \"capture.ok\"\n";
    let stage = Stage::with_script("op-id", &step.repeat(3));
    let other = "01QAP8QZ000000000000000000";
    let own = example("kbp", "capture.ok")["stdout"]["op"]
        .as_str()
        .unwrap()
        .to_owned();
    let cases: [(&[&str], &str); 3] = [
        (&["capture", "--op", other, "--json"], other),
        (&["capture", &format!("--op={other}"), "--json"], other),
        (&["capture", "--json"], &own),
    ];
    for (args, expected) in cases {
        let output = stage.call("kbp", args);
        let mut stdout = example("kbp", "capture.ok")["stdout"].clone();
        stdout["op"] = json!(expected);
        assert_eq!(reply(&output), stdout);
        assert_eq!(text(&output.stderr), op_stderr(expected));
    }
}

#[test]
fn value_file_gets_only_the_new_lines_of_its_own_product() {
    let step = "[[kbp.steps]]\nop = \"open\"\nexample = \"open.level4-codex\"\n";
    let stage = Stage::with_script("value-file", &step.repeat(2));
    let ai_file = example("kbp", "open.level4-codex")["ai_file"].clone();
    let before = ai_file["before"].as_array().unwrap().len();
    let added = ai_file["after"].as_array().unwrap()[before..].to_vec();
    assert!(!added.is_empty());
    let path = stage.dir.join("ai.jsonl");
    fs::write(&path, "{\"ai\":{\"all\":\"allow\"}}\n").unwrap();

    // ほかの製品の変数は見ない。渡されていなければ、何もしない。
    let output = stage
        .command("kbp", &["open", "x", "--json"])
        .env("WMH_AI", "@ai.jsonl")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 1);

    let output = stage
        .command("kbp", &["open", "x", "--json"])
        .env("KBP_AI", "@ai.jsonl")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let written: Vec<Value> = fs::read_to_string(&path)
        .unwrap()
        .lines()
        .skip(1)
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(written, added);
}
