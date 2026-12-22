//! 本物の `contracts/` の例を、3製品すべて1回ずつ返す。
//! 例をそのまま台本の段にするので、台本の順に返ることの確かめにもなる。

mod common;

use std::fs;

use common::*;
use serde_json::{Value, json};

fn lines(values: &Value) -> Vec<Value> {
    values.as_array().unwrap().clone()
}

fn every_example_is_returned_as_it_is(product: &str) {
    let list = examples(product);
    assert!(!list.is_empty());
    let script: String = list
        .iter()
        .map(|(name, example)| {
            format!(
                "[[{product}.steps]]\nop = {}\nexample = \"{name}\"\n",
                example["op"]
            )
        })
        .collect();
    let stage = Stage::with_script(&format!("examples-{product}"), &script);
    let value_file = stage.dir.join("run/thread-K/ai.jsonl");
    fs::create_dir_all(value_file.parent().unwrap()).unwrap();

    let mut calls = 0;
    for (name, example) in &list {
        let label = format!("{product} {name}");
        let argv: Vec<&str> = example["argv"]
            .as_array()
            .unwrap()
            .iter()
            .skip(1)
            .map(|a| a.as_str().unwrap())
            .collect();
        let mut command = stage.command(product, &argv);
        for (key, value) in example["env"].as_object().unwrap() {
            command.env(key, value.as_str().unwrap());
        }
        if let Some(before) = example["ai_file"].get("before") {
            let text: String = lines(before).iter().map(|l| format!("{l}\n")).collect();
            fs::write(&value_file, text).unwrap();
        }
        let input = match &example["input"] {
            Value::Null if argv.contains(&"-") => Some("架空の文字列".to_owned()),
            Value::Null => None,
            input => Some(input.to_string()),
        };
        let output = match &input {
            Some(input) => run_with_input(command, input),
            None => command.output().unwrap(),
        };
        calls += 1;

        assert_eq!(reply(&output), example["stdout"], "{label}");
        assert_eq!(
            output.status.code(),
            example["exit"].as_i64().map(|e| e as i32),
            "{label}"
        );
        // 変更の操作の例は `--op` を持つ。
        let op = argv
            .iter()
            .position(|a| *a == "--op")
            .map(|i| op_stderr(argv[i + 1]));
        assert_eq!(text(&output.stderr), op.unwrap_or_default(), "{label}");
        if let Some(after) = example["ai_file"].get("after") {
            let written: Vec<Value> = fs::read_to_string(&value_file)
                .unwrap()
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect();
            assert_eq!(written, lines(after), "{label}");
        }
        let row = stage.rows().pop().unwrap();
        assert_eq!(row["seq"], json!(calls), "{label}");
        assert_eq!(row["product"], json!(product), "{label}");
        assert_eq!(row["args"], json!(argv), "{label}");
        assert_eq!(row["env"], example["env"], "{label}");
        assert_eq!(row["stdin"], json!(input), "{label}");
        assert_eq!(row["stdout"], example["stdout"], "{label}");
        assert_eq!(row["exit"], example["exit"], "{label}");
        assert_eq!(row["reply"]["example"], json!(name), "{label}");
        assert_eq!(row["stand_in_error"], Value::Null, "{label}");
    }
    assert_eq!(stage.rows().len(), calls);
}

#[test]
fn every_wmh_example() {
    every_example_is_returned_as_it_is("wmh");
}

#[test]
fn every_kbp_example() {
    every_example_is_returned_as_it_is("kbp");
}

#[test]
fn every_acz_example() {
    every_example_is_returned_as_it_is("acz");
}
