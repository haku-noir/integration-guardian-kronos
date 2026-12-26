//! 例のシナリオを終わりまで流す。進行役が、間違って「合格」と言う道筋をふさぐ。

#![cfg(windows)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Mutex;
use std::thread;

use common::*;
use runner::plan::{Allowed, Varies};
use runner::report::Report;
use runner::scenario::Scenario;
use runner::scenarios::capture_reply_lost;
use runner::suite;
use runner::verdict::Outcome::{self, Fail, Invalid};
use serde_json::{Value, json};

const LEAD: &str = "wmh:actor/01QAP36BD0GTZ9MNBP5MRPMC16";

/// 数え方と関わらない試験に使う、例のシナリオを短くしたもの。
fn short() -> Scenario {
    let mut scenario = capture_reply_lost();
    scenario.plan.uses = vec!["kbp"];
    scenario.plan.checks = vec!["投入の数"];
    scenario.plan.unguarded.falls = vec![("投入の数", json!(2))];
    scenario.steps = Box::new(|t| {
        let (agent, person) = (t.agent("claude", LEAD)?, t.person(LEAD));
        let op = t.id();
        let send = |label| {
            let ask = agent.ask("kbp", label, &["capture"]).op(&op);
            ask.input(json!({"body": "架空の気づき"})).run()
        };
        send("1回目")?;
        send("送り直し")?.reply()?;
        let links = person.ask("kbp", "一覧", &["links", &agent.source()]);
        let links = links.run()?;
        t.check("投入の数", &links, links.refs("kbp:entry/")?.len(), 1);
        Ok(())
    });
    scenario
}

/// `mode` の製品と、`change` で変えた短いシナリオで流す。
fn after(folder: &Folder, mode: Value, change: impl FnOnce(&mut Scenario)) -> Report {
    let settings = folder.settings(&[("kbp", mode)], "stop_ms = 2000");
    let mut scenario = short();
    change(&mut scenario);
    suite::run(&settings, &[scenario], 4)
}

#[track_caller]
fn says(report: &Report, outcome: Outcome, why: &str) {
    let body = &report.body;
    assert_eq!(report.outcome, outcome, "{body:#}");
    let scenario = &body["scenarios"][0];
    assert!(
        scenario["reasons"].to_string().contains(why),
        "{why}: {body:#}"
    );
    // 通らなかった場所は、すべて残して示す。
    for flow in scenario["flows"].as_array().unwrap() {
        assert!(Path::new(flow["place"].as_str().unwrap()).is_dir());
    }
    assert!(report.passed(true).is_err());
}

fn runner(folder: &Folder, args: &[&str]) -> Output {
    let mut command = Command::new(launcher());
    command.current_dir(&folder.0).args(args);
    // 呼ぶ側にある鍵が、製品にも結果にも渡らないことを見る。
    command
        .env("ACZ_TOKEN", "leaked-token")
        .env("KBP_DATA", "C:/leaked");
    command.output().unwrap()
}

/// フォルダの中の、全部の文字のファイル。
fn all_text(folder: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(all_text(&path));
        } else if let Ok(text) = fs::read_to_string(&path) {
            found.push((path, text));
        }
    }
    found
}

/// IGK-3 の例。守りありで1件、守りを外すと2件になる。
#[test]
fn the_example_passes_as_a_stand_in() {
    let folder = Folder::new("example");
    let secret = json!({"title": "http://127.0.0.1/#open=leaked-ticket"});
    folder.settings(&[("wmh", json!({})), ("kbp", secret)], "");
    let args = [
        "run",
        "--settings",
        "igk.toml",
        "--out",
        "out",
        "--only",
        "S7-capture-reply",
    ];
    let output = runner(&folder, &args);
    let table = String::from_utf8(output.stdout).unwrap();
    // 代役の合格は、本物の合格と終了コードを分け、合格の記録に入れない。
    assert_eq!(output.status.code(), Some(3), "{table}");
    assert!(table.starts_with("# 結果：合格（代役）"), "{table}");
    assert!(table.contains("つながったとは言えない"), "{table}");
    assert!(
        table.contains("| IGK-3 | 合格（代役） | S7-capture-reply |"),
        "{table}"
    );
    assert!(table.contains("| IGK-4 | 未確認 |  |"), "{table}");
    assert!(!folder.0.join("out/passed.json").exists());

    let text = fs::read_to_string(folder.0.join("out/result.json")).unwrap();
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        (&body["outcome"], &body["stand_in"]),
        (&json!("pass"), &json!(true))
    );
    assert_eq!(body["products"]["kbp"]["version"]["product"], "0.0.1");
    assert_eq!(
        body["products"]["kbp"]["exe_sha256"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    assert!(body["contracts"]["bundle"].is_string());
    for from in ["igk", "contracts"] {
        assert_eq!(body[from]["commit"].as_str().unwrap().len(), 40);
        assert!(body[from]["changed"].is_boolean());
    }
    let flows = body["scenarios"][0]["flows"].as_array().unwrap();
    let saved: Vec<&Value> = flows.iter().map(|f| &f["checks"][4]["observed"]).collect();
    let (one, two) = (json!(["A"]), json!(["A", "B"]));
    assert_eq!(saved, [&one, &one, &two, &two]);
    // 通った場所は消す。
    assert_eq!(fs::read_dir(folder.0.join("places")).unwrap().count(), 0);

    // 前の結果が残るフォルダと、ほかの実行が使っているフォルダには、書かない。
    fs::create_dir(folder.0.join("busy")).unwrap();
    let lock = fs::File::create(folder.0.join("busy/runner.lock")).unwrap();
    lock.lock().unwrap();
    let busy = runner(&folder, &["run", "--settings", "igk.toml", "--out", "busy"]);
    assert_eq!(busy.status.code(), Some(2));
    assert_eq!(fs::read_dir(folder.0.join("busy")).unwrap().count(), 1);
    drop(lock);
    // 断るときも、前からあるファイルの中身は変えない。
    fs::write(folder.0.join("out/runner.lock"), "前の中身").unwrap();
    assert_eq!(runner(&folder, &args).status.code(), Some(2));
    let left = fs::read_to_string(folder.0.join("out/runner.lock")).unwrap();
    assert_eq!(left, "前の中身");
    for wrong in [
        &[
            "run",
            "--settings",
            "igk.toml",
            "--out",
            "new",
            "--only",
            "S0",
        ] as &[&str],
        &["run", "--settings", "igk.toml"],
        &["run", "--settings", "none.toml", "--out", "new"],
        &[],
    ] {
        assert_eq!(runner(&folder, wrong).status.code(), Some(2), "{wrong:?}");
    }
}

#[test]
fn a_failure_shows_what_differed_and_leaks_nothing() {
    let folder = Folder::new("fails");
    let mode = json!({"again": true, "title": "http://127.0.0.1/#open=leaked-ticket"});
    folder.settings(&[("wmh", json!({})), ("kbp", mode)], "");
    let args = [
        "run",
        "--settings",
        "igk.toml",
        "--out",
        "out",
        "--only",
        "S7-capture-reply",
    ];
    let output = runner(&folder, &args);
    let table = String::from_utf8(output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(1), "{table}");
    // 何が違い、どの呼び出しで、どこに残したか。
    let what = "守りあり: 確かめ「送り直しの後の投入」（呼び出し12「送り直しの後（一覧）」）: 期待は [\"A\"]、実際は [\"A\",\"B\"]";
    assert!(table.contains(what), "{table}");
    let id = "S7-capture-reply-with-1-2`";
    let shown = |line: &str| line.contains("守りあり") && line.ends_with(id);
    assert!(table.lines().any(shown), "{table}");

    // 結果にも、残した場所の中継役の記録にも、鍵と番号札は出ない。製品が自分で持つものは除く。
    let kept = all_text(&folder.0.join("places")).into_iter();
    let kept = kept.filter(|(path, _)| !path.ends_with("mode.json"));
    let texts: Vec<_> = kept.chain(all_text(&folder.0.join("out"))).collect();
    assert!(
        texts
            .iter()
            .any(|(path, text)| path.ends_with("calls.jsonl") && text.contains("#open="))
    );
    for (path, text) in texts {
        assert!(!text.contains("leaked"), "{}", path.display());
    }
    assert!(!table.contains("leaked"));
}

#[test]
fn a_guard_that_does_not_matter_fails() {
    let folder = Folder::new("harmless");
    // 起きるが、結果を変えない行。
    let report = after(&folder, json!({}), |scenario| {
        let row = json!({"name": "待つだけ", "product": "kbp", "op": "capture", "nth": 2,
                         "do": "delay", "when": "call", "ms": 1});
        scenario.plan.unguarded.faults[0].row = row;
    });
    says(&report, Fail, "守りを外しても落ちない");

    // 別の理由で落ちる。返事がなく、確かめまで進まない。
    let folder = Folder::new("other-reason");
    let report = after(&folder, json!({}), |scenario| {
        let row = json!({"name": "止める", "product": "kbp", "op": "capture", "nth": 2,
                         "do": "stop_before"});
        scenario.plan.unguarded.faults[0].row = row;
    });
    says(&report, Invalid, "返事を読めない");

    // 守りを外す前に落ちる。用意の段で失敗したものを、守りが効いたと読まない。
    let folder = Folder::new("before");
    let report = after(&folder, json!({}), |scenario| {
        let row = json!({"name": "初めに断る", "product": "kbp", "op": "capture",
                         "do": "refuse", "code": "busy"});
        scenario.plan.faults.clear();
        scenario.plan.unguarded.faults[0].row = row;
        scenario.plan.unguarded.faults[0].at = vec!["送り直し"];
    });
    says(&report, Invalid, "書いていない呼び出し1（1回目）");
}

#[test]
fn a_script_that_never_happens_is_invalid() {
    let folder = Folder::new("never");
    let report = after(&folder, json!({}), |scenario| {
        scenario.plan.faults[0].row["nth"] = json!(9);
    });
    says(&report, Invalid, "起きていない");
}

#[test]
fn bad_products_fail_even_when_the_checks_hold() {
    let shape = "製品の違反（呼び出し3「一覧」、kbp links、shape）";
    let cases = [
        // 約束にない形で返す。確かめは値を読めないが、違反の方を先に見る。
        ("shape", json!({"break": "links"}), Fail, shape),
        (
            "leftover",
            json!({"leave": "links"}),
            Fail,
            "残ったプロセス: 「一覧」（呼び出し3）",
        ),
        // 一覧に続きがあれば、二重の投入が隠れるので、数えない。
        ("more", json!({"more": true}), Invalid, "全部を示していない"),
    ];
    thread::scope(|scope| {
        for (name, mode, outcome, why) in cases {
            scope.spawn(move || {
                let folder = Folder::new(name);
                says(&after(&folder, mode, |_| {}), outcome, why);
            });
        }
    });
}

/// 初めの1件を許しても、送り直しで出た同じ種類の違反は許さない。
#[test]
fn an_allowed_violation_does_not_cover_another_call() {
    let folder = Folder::new("allowed");
    let report = after(&folder, json!({"break": "capture"}), |scenario| {
        scenario.plan.allows.push(Allowed {
            at: "1回目",
            count: 1,
            product: "kbp",
            op: "capture",
            kind: "shape",
            reason: "前の版の形",
        });
    });
    says(
        &report,
        Fail,
        "製品の違反（呼び出し2「送り直し」、kbp capture、shape）",
    );
}

/// 確かめがすべて期待どおりに見えて、実は悪い製品。同じ動きの製品は、合格のままにする。
#[test]
fn subtle_faults_do_not_pass() {
    let cases = [
        ("double", Fail, "1回目の後の投入"),
        ("orphan", Fail, "送り直しの後の投入"),
        ("body", Fail, "1回目の投入の中身が変わらない"),
        ("lost", Fail, "送り直しの後の投入"),
        ("unindexed", Fail, "resolve と show の答えの違い"),
        ("bad_b", Fail, "送り直しの投入の中身"),
        ("source", Fail, "show と links の発端の違い"),
        // 正しい製品。本文を `\uXXXX` で書き、逆の順に答え、決めた呼び出しの回数、文の中のID、場所が変わる。
        ("good", Outcome::Pass, ""),
        ("wrongref", Fail, "1回目の投入の中身"),
        ("busy", Fail, "送り直しが成功した"),
        ("prep", Invalid, "守りを外す前から"),
        ("ai", Fail, "毎回同じ結果にならない"),
        ("nested", Fail, "毎回同じ結果にならない"),
        ("title", Fail, "毎回同じ結果にならない"),
    ];
    let wrong: Mutex<Vec<String>> = Mutex::default();
    thread::scope(|scope| {
        for (index, (probe, outcome, why)) in cases.into_iter().enumerate() {
            let wrong = &wrong;
            scope.spawn(move || {
                let folder = Folder::new(probe);
                let products = [("kbp", json!({"probe": probe})), ("wmh", json!({}))];
                let settings = folder.settings(&products, "");
                // `prep` から後は、数え方と関わらない。
                let made = if index < 10 {
                    capture_reply_lost
                } else {
                    short
                };
                let mut scenario = made();
                scenario.plan.uses = vec!["wmh", "kbp"];
                if probe == "good" {
                    scenario.plan.varies.push(Varies {
                        product: "wmh",
                        op: "version",
                        reader: "",
                        reason: "定期の問い合わせ",
                    });
                }
                let report = suite::run(&settings, &[scenario], 2);
                let reasons = &report.body["scenarios"][0]["reasons"];
                if report.outcome != outcome || !reasons.to_string().contains(why) {
                    let mut wrong = wrong.lock().unwrap();
                    wrong.push(format!("{probe}: {:?} {reasons:#}", report.outcome));
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn one_by_one_and_together_are_the_same() {
    let folder = Folder::new("together");
    let settings = folder.settings(&[("kbp", json!({"again": true}))], "");
    let scenarios = [short()];
    let told = |jobs: usize| {
        let mut body = suite::run(&settings, &scenarios, jobs).body;
        for row in body["scenarios"].as_array_mut().unwrap() {
            for flow in row["flows"].as_array_mut().unwrap() {
                flow["place"] = Value::Null;
            }
        }
        (body["scenarios"].clone(), body["rules"].clone())
    };
    assert_eq!(told(1), told(8));
}

#[test]
fn nothing_run_is_not_a_pass() {
    let folder = Folder::new("nothing");
    let settings = folder.settings(&[("kbp", json!({}))], "");
    assert_eq!(suite::run(&settings, &[], 1).outcome, Invalid);
    // 使う製品の指定がない。
    let folder = Folder::new("unset");
    let settings = folder.settings(&[("wmh", json!({}))], "");
    let report = suite::run(&settings, &[capture_reply_lost()], 4);
    assert_eq!(report.outcome, Invalid);
    // 試験用の製品を、本物として指定した。
    let folder = Folder::new("mistaken");
    let mut settings = folder.settings(&[("kbp", json!({}))], "");
    settings.products.get_mut("kbp").unwrap().stand_in = false;
    let report = suite::run(&settings, &[capture_reply_lost()], 1);
    assert_eq!(report.outcome, Invalid);
    assert!(report.body["reasons"].to_string().contains("試験用の製品"));
    // 版を尋ねただけで違反があれば、シナリオを流さない。
    let folder = Folder::new("version");
    let report = after(&folder, json!({"break": "version"}), |_| {});
    assert_eq!(report.outcome, Fail);
    assert!(report.body["scenarios"].as_array().unwrap().is_empty());
    let reasons = report.body["reasons"].to_string();
    assert!(
        reasons.contains("製品の違反（呼び出し1「kbp」、kbp version、shape）"),
        "{reasons}"
    );
}

/// 本物の代役（`crates/stand-in`）。例を返せる分だけでは、シナリオは通らない。
#[test]
fn a_stand_in_without_an_example_is_invalid() {
    let folder = Folder::new("stand-in");
    let product = folder.0.join("product");
    fs::create_dir_all(&product).unwrap();
    fs::copy(tool("stand-in"), product.join("kbp.exe")).unwrap();
    let script = format!(
        "contracts = {}\nlog = \"calls.jsonl\"\n\
         [[kbp.always]]\nop = \"version\"\nexample = \"version.ok\"\n\
         [[kbp.steps]]\nop = \"capture\"\nexample = \"capture.ok\"\n",
        json!(contracts())
    );
    fs::write(product.join("stand-in.toml"), script).unwrap();
    let load = |stand_in: bool| {
        let text = format!(
            "relay = {}\ncontracts = {}\nplaces = \"places\"\n\
             [kbp]\nexe = \"kbp.exe\"\nfolder = \"product\"\nstand_in = {stand_in}\n",
            json!(tool("relay")),
            json!(contracts())
        );
        fs::write(folder.0.join("igk.toml"), text).unwrap();
        runner::settings::Settings::load(&folder.0.join("igk.toml"))
    };
    let error = load(false).err().unwrap();
    assert!(error.contains("代役なのに"), "{error}");
    let mut settings = load(true).unwrap();
    settings.launcher = launcher();
    let report = suite::run(&settings, &[short()], 4);
    says(&report, Invalid, "代役の誤り");
}
