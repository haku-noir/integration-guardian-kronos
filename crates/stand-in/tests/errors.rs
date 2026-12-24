//! 代役の誤り。終了コード70、標準出力は空、標準エラーは1行。黙って成功にしない。

mod common;

use std::fs;
use std::process::Output;

use common::*;
use serde_json::Value;

/// 呼び出しに当てはまる段。失敗した呼び出しが段を使わないことの確かめに使う。
const GOOD: &str = "[[kbp.steps]]\nop = \"capture\"\nexample = \"capture.ok\"\n";
const CALL: [&str; 2] = ["capture", "--json"];

fn assert_error(output: &Output, reason: &str) {
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(70), "{reason}: {stderr}");
    assert_eq!(text(&output.stdout), "", "{reason}");
    assert!(
        stderr.starts_with("代役の誤り: ") && stderr.lines().count() == 1,
        "{reason}: {stderr}"
    );
    assert!(stderr.contains(reason), "{reason}: {stderr}");
}

/// 記録に、誤りの印がある1行が残り、段は使われていない。
fn assert_recorded(stage: &Stage, reason: &str) {
    let rows = stage.rows();
    let row = rows.last().unwrap();
    assert!(
        row["stand_in_error"].as_str().unwrap().contains(reason),
        "{row}"
    );
    assert_eq!(row["exit"], 70);
    assert_eq!(row["step"], Value::Null);
    assert_eq!(row["stdout"], Value::Null);
}

#[test]
fn name_that_is_not_a_product() {
    let stage = Stage::with_script("name", GOOD);
    let reason = "wmh、kbp、acz でない";
    assert_error(&stage.call("other", &CALL), reason);
    assert_recorded(&stage, reason);
}

#[test]
fn name_is_case_insensitive() {
    let stage = Stage::with_script("case", GOOD);
    assert_eq!(stage.call("KBP", &CALL).status.code(), Some(0));
}

/// 記録の場所が分からないので、記録もない。
#[test]
fn config_that_gives_no_log() {
    let stage = Stage::new("no-config");
    assert_error(&stage.call("kbp", &CALL), "設定を読めない");

    fs::create_dir(stage.dir.join("stand-in.toml")).unwrap();
    assert_error(&stage.call("kbp", &CALL), "設定を読めない");
    fs::remove_dir(stage.dir.join("stand-in.toml")).unwrap();

    stage.config("log = \n");
    assert_error(&stage.call("kbp", &CALL), "設定がTOMLでない");

    stage.config("contracts = \"c\"\n");
    assert_error(&stage.call("kbp", &CALL), "log");
    assert!(!stage.log().exists());
}

#[test]
fn bad_settings_are_found_when_loading() {
    let step = |body: &str| format!("{GOOD}[[kbp.steps]]\n{body}\n");
    let cases = [
        ("extra = 1\n".to_owned(), "設定の形が違う"),
        (format!("{GOOD}[kpb]\n"), "設定の形が違う"),
        (
            step("op = \"match\"\nexample = \"match.ok\"\ncontain = \"x\""),
            "設定の形が違う",
        ),
        (
            step("op = \"match\"\nexample = \"match.none\""),
            "例 match.none を読めない",
        ),
        (step("op = \"match\"\nexample = \"capture.ok\""), "と違う"),
        (
            step("op = \"explode\"\nfail = \"busy\""),
            "操作の一覧にない操作",
        ),
        (
            step("op = \"match\"\nfail = \"broken\""),
            "この製品にない失敗の記号",
        ),
        (
            step("op = \"match\"\nfail = \"busy\"\nexample = \"match.ok\""),
            "どちらか一方",
        ),
        (step("op = \"match\""), "どちらか一方"),
        (
            step("op = \"match\"\nexample = \"match.ok\"\nrule = \"KBP-1\""),
            "fail と一緒",
        ),
        (
            format!("{GOOD}[[kbp.always]]\nop = \"capture\"\nfail = \"busy\"\n"),
            "両方に、同じ操作",
        ),
        // 呼ばれない製品の台本も、読み込みで確かめる。
        (
            format!("{GOOD}[[wmh.steps]]\nop = \"list\"\nexample = \"list.none\"\n"),
            "wmh.steps の1番目",
        ),
        (
            format!("{GOOD}[[acz.always]]\nop = \"resolve\"\nfail = \"conflict\"\n"),
            "acz.always の1番目",
        ),
    ];
    for (i, (script, reason)) in cases.iter().enumerate() {
        let stage = Stage::with_script(&format!("settings-{i}"), script);
        assert_error(&stage.call("kbp", &CALL), reason);
        assert_recorded(&stage, reason);
    }
}

#[test]
fn contracts_that_cannot_be_used() {
    let stage = Stage::new("contracts");
    let fake = stage.dir.join("contracts");
    stage.config_at(&fake, GOOD);
    assert_error(&stage.call("kbp", &CALL), "操作の一覧を読めない");

    let examples = fake.join("kbp-io/examples");
    fs::create_dir_all(&examples).unwrap();
    fs::copy(
        contracts().join("kbp-io/ops.json"),
        fake.join("kbp-io/ops.json"),
    )
    .unwrap();
    fs::write(examples.join("capture.ok.json"), "{").unwrap();
    assert_error(&stage.call("kbp", &CALL), "の形が違う");

    fs::write(
        examples.join("capture.ok.json"),
        r#"{"op":"capture","exit":0,"stdout":{},"ai_file":{"before":[1],"after":[2]}}"#,
    )
    .unwrap();
    assert_error(&stage.call("kbp", &CALL), "書き足しの形でない");
    assert_eq!(stage.rows().len(), 3);
}

#[test]
fn calls_that_do_not_fit_the_script_use_no_step() {
    let script = "[[kbp.steps]]\nop = \"capture\"\ncontains = \"--input\"\nexample = \"capture.ok\"\n\
         [[kbp.always]]\nop = \"open\"\ncontains = \"codex\"\nexample = \"open.level1\"\n\
         [[wmh.always]]\nop = \"version\"\nexample = \"version.ok\"\n";
    let stage = Stage::with_script("fit", script);
    let cases: [(&str, &[&str], &str); 9] = [
        ("kbp", &["match", "--json"], "1番目の段は capture"),
        ("kbp", &["capture", "--json"], "--input を含む"),
        ("kbp", &["capture", "--input=x"], "--json がない"),
        ("kbp", &["explode", "--json"], "操作が分からない"),
        (
            "kbp",
            &["--space", "main", "capture", "--json"],
            "操作が分からない",
        ),
        ("kbp", &[], "操作が分からない"),
        (
            "kbp",
            &["capture", "--input=x", "--json", "--op"],
            "--op の値がない",
        ),
        ("kbp", &["open", "a", "--json"], "当てはまる返事がない"),
        // 台本のない製品。
        ("acz", &["version", "--json"], "台本が尽きた"),
    ];
    for (product, args, reason) in cases {
        assert_error(&stage.call(product, args), reason);
        assert_recorded(&stage, reason);
    }
    let good = ["capture", "--input=x", "--json"];
    assert_eq!(stage.call("kbp", &good).status.code(), Some(0));
    assert_eq!(stage.rows().last().unwrap()["step"], 1);
    assert_error(&stage.call("kbp", &good), "台本が尽きた");
}

#[test]
fn log_that_cannot_be_used() {
    let stage = Stage::with_script("log-dir", GOOD);
    fs::create_dir(stage.log()).unwrap();
    assert_error(&stage.call("kbp", &CALL), "記録を使えない");

    let stage = Stage::with_script("log-broken", GOOD);
    fs::write(stage.log(), "こわれた行\n").unwrap();
    assert_error(&stage.call("kbp", &CALL), "記録が壊れている");
    assert_eq!(fs::read_to_string(stage.log()).unwrap(), "こわれた行\n");
}

#[test]
fn value_file_that_cannot_be_written() {
    let script = "[[kbp.steps]]\nop = \"open\"\nexample = \"open.level1\"\n";
    let stage = Stage::with_script("value-file-error", script);
    fs::write(stage.dir.join("ai.jsonl"), "").unwrap();
    let cases = [
        ("ai.jsonl", "@<ファイル> の形でない"),
        ("@none/ai.jsonl", "書き足せない"),
    ];
    for (value, reason) in cases {
        let output = stage
            .command("kbp", &["open", "x", "--json"])
            .env("KBP_AI", value)
            .output()
            .unwrap();
        assert_error(&output, reason);
        assert_recorded(&stage, reason);
    }
    assert_eq!(fs::read_to_string(stage.dir.join("ai.jsonl")).unwrap(), "");
}
