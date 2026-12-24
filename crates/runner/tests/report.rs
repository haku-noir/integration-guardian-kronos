//! 結果の記録。

mod common;

use common::*;
use runner::report::Report;
use runner::verdict::Outcome::Pass;
use serde_json::{Value, json};

/// 合格の記録は、3製品を本物で、すべての決まりについて通したときだけ残す。
#[test]
fn a_pass_is_recorded_only_when_everything_was_real_and_checked() {
    let folder = Folder::new("record");
    let products = ["wmh", "kbp", "acz"].map(|name| (name, json!({})));
    let settings = folder.settings(&products, "");
    let mut report = Report::new(&settings, "x");
    assert_eq!(report.outcome, Pass);
    for product in report.body["products"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        product["stand_in"] = json!(false);
        product["version"] = json!({"product": "1.0.0", "contract": "0.9"});
    }
    for rule in report.body["rules"].as_array_mut().unwrap() {
        rule["outcome"] = json!("pass");
    }
    let passed = report.passed(true).unwrap();
    assert_eq!(passed["products"]["acz"]["version"]["product"], "1.0.0");
    assert!(passed["contracts"]["bundle"].is_string());
    assert_eq!(report.exit(), 0);
    // どれか1つでも欠ければ、残さない。
    assert!(report.passed(false).is_err());
    let changes: [fn(&mut Value); 6] = [
        |b| b["rules"][3]["outcome"] = Value::Null,
        |b| b["rules"][3]["outcome"] = json!("invalid"),
        |b| b["products"]["wmh"]["stand_in"] = json!(true),
        |b| b["products"]["wmh"]["version"] = Value::Null,
        |b| b["products"]["acz"]["version"]["contract"] = Value::Null,
        |b| b["igk"]["commit"] = Value::Null,
    ];
    let body = report.body.clone();
    for (index, change) in changes.into_iter().enumerate() {
        report.body = body.clone();
        change(&mut report.body);
        assert!(report.passed(true).is_err(), "{index}");
    }
}
