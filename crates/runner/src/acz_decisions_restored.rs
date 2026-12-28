//! WMHを控えから戻しても、届けた判断は二重に届かず、消えた判断は「残っていない」と一度示し、決め直すと
//! また一度届くこと（IGK-7・8）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の11章「`resync` を受けたとき」から書く。
//!
//! 守りを外すと、WMHの `changes` の `resync` の断りを `unavailable` に替え、ACZに戻ったことを気付かせない。

use serde_json::{Value, json};

use crate::acz_deciding::{Deciding, asking, cli};
use crate::acz_decisions::sorted;
use crate::acz_linked::{actor, timed};
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::trial::{Step, Trial};

const CHECKS: [&str; 4] = [
    "決定は、待っている会話に一度ずつ届く",
    "決定の後の控えに戻しても、増えない",
    "決定の前の控えに戻すと、残っていないと一度ずつ示す",
    "決め直すと、もう一度届く",
];

/// WMHの控えを作り、番号を返す。
fn backup(d: &Deciding, label: &str) -> Step<String> {
    let ask = d.stage.person.ask("wmh", label, &["backup", "create"]);
    let made = d.stage.change(ask.input(json!({})))?;
    let id = made["data"]["backup"]["id"].as_str();
    Ok(id.ok_or("控えの番号がない")?.to_owned())
}

fn restore(d: &Deciding, label: &str, backup: &str) -> Step<()> {
    d.desk.kill()?;
    let input = json!({ "backup": backup });
    d.stage.restore_from("wmh", label, input)?.succeeded()?;
    d.desk.restart(&format!("{label}の後で始め直す"))?;
    d.release(label)?;
    d.read(&["wmh"], 1)
}

fn steps(t: &Trial) -> Step<()> {
    let report = |n: &str| {
        let (task, input) = (format!("<作業{n}"), format!("報告{n}.json"));
        [
            cli("wmh", &["task", "take", &task]),
            cli("wmh", &["run", "start", &task]),
            cli("wmh", &["run", "report", &task, "--input", &input]),
        ]
    };
    let works = [
        // 決めない問いを残し、ACZがWMHの変化を読み続けるようにする。
        ("問い", vec![asking("甲"), asking("乙")]),
        ("報告", [report("甲"), report("乙")].concat()),
    ];
    let mut d = Deciding::open(t, &works)?;
    let admin = d.stage.admin.clone();
    for mark in ["甲", "乙"] {
        Deciding::question(t, &admin, "問い", mark)?;
    }
    let who = actor(&d.desk, "報告の担当", d.talk("報告")?)?;
    let mut tasks = vec![];
    for mark in ["甲", "乙"] {
        let input = json!({"title": format!("架空の作業{mark}"), "purpose": "架空の目的",
            "conditions": ["架空の条件"], "scope": "架空の範囲",
            "requester": admin, "assignee": who, "ready": true});
        let label = format!("作業{mark}を作る");
        let ask = d.stage.person.ask("wmh", &label, &["task", "add"]);
        let made = d.stage.change(ask.input(input))?;
        let task = made["data"]["items"][0]["ref"].as_str();
        let task = task.ok_or("作業の参照がない")?.to_owned();
        t.plant(&format!("work/報告/作業{mark}"), &task)?;
        let report = json!({"result": "succeeded", "summary": "架空の要約", "body": "架空の本文"});
        t.plant(&format!("work/報告/報告{mark}.json"), &report.to_string())?;
        tasks.push(task);
    }
    d.say("頼み")?;
    let made = d.made("問い", 2)?;
    let question = d.named(&made[0], "問い甲")?;
    d.made("報告", 6)?;
    d.read(&["wmh"], 1)?;

    let before = backup(&d, "決める前の控え")?;
    d.desk.kill()?;
    d.conclude("問い甲を確定", &question)?;
    for (task, name, how) in [
        (&tasks[0], "報告甲", "accept"),
        (&tasks[1], "報告乙", "return"),
    ] {
        let item = d.shown("wmh", &format!("{name}の作業を開く"), task)?;
        let report = item["detail"]["report_in_review"].clone();
        d.named(&json!({ "ref": report }), name)?;
        let input = match how {
            "accept" => json!({ "report": report }),
            _ => json!({"reason": "架空の訳の目印参"}),
        };
        let rev = item["rev"].to_string();
        let words = ["task", how, task, "--expect", &rev];
        d.decide("wmh", &format!("{name}を決める"), &words, input)?;
    }
    let after = backup(&d, "決めた後の控え")?;
    d.desk.restart("決めた後に始め直す")?;
    d.read(&["wmh"], 1)?;

    let one = |on: &str, words: &[&str]| json!([[on], words]);
    let concluded = || one("問い甲", &["確定", "目印甲二"]);
    let accepted = || one("報告甲", &["受け入れ"]);
    let returned = || one("報告乙", &["差し戻", "目印参"]);
    let vanished = |on: &str| one(on, &["残っていない"]);
    let first = sorted(json!({"問い": [concluded()], "報告": [accepted(), returned()]}));
    let call = d.desk.ended("届いた後", d.talk("報告")?)?;
    t.check(CHECKS[0], &call, d.delivered()?, first.clone());

    restore(&d, "決めた後の控えに戻す", &after)?;
    let call = d.desk.ended("後の控えの後", d.talk("報告")?)?;
    t.check(CHECKS[1], &call, d.delivered()?, first);

    restore(&d, "決める前の控えに戻す", &before)?;
    let call = d.desk.ended("前の控えの後", d.talk("報告")?)?;
    let both = [
        accepted(),
        returned(),
        vanished("報告甲"),
        vanished("報告乙"),
    ];
    let gone = sorted(json!({"問い": [concluded(), vanished("問い甲")], "報告": both}));
    let notices = d.notices(&["ruling_vanished"])?;
    let expected = json!([
        ["問い", "ruling_vanished", "問い甲"],
        ["報告", "ruling_vanished", "報告乙"],
        ["報告", "ruling_vanished", "報告甲"],
    ]);
    let expected = list_sorted(expected);
    t.check(
        CHECKS[2],
        &call,
        json!([d.delivered()?, notices]),
        json!([gone, expected]),
    );

    d.conclude("問い甲を決め直す", &question)?;
    d.read(&["wmh"], 1)?;
    let call = d.desk.ended("決め直した後", d.talk("問い")?)?;
    let again = sorted(json!({
        "問い": [concluded(), concluded(), vanished("問い甲")],
        "報告": both,
    }));
    t.check(CHECKS[3], &call, d.delivered()?, again);
    Ok(())
}

fn list_sorted(mut value: Value) -> Value {
    if let Some(found) = value.as_array_mut() {
        found.sort_by_cached_key(Value::to_string);
    }
    value
}

pub fn scenario() -> Scenario {
    let title = "WMHを控えから戻しても、判断は二重に届かず、消えた判断は残っていないと示す";
    let unseen = json!({"name": "戻ったことを気付かせない", "product": "wmh", "op": "changes",
        "contains": "--after", "do": "rewrite_reply", "times": "all",
        "set": {"$.error.code": "unavailable"}});
    // 守りを外す前の比べ方に、進行役の呼び出しが1つ要る。結果は変えない。
    let wait = json!({"name": "起票を1ミリ秒待たせる", "product": "wmh", "op": "task add",
                      "do": "delay", "when": "call", "ms": 1});
    let one = |on: &str, words: &[&str]| json!([[on], words]);
    let first = sorted(json!({
        "問い": [one("問い甲", &["確定", "目印甲二"])],
        "報告": [one("報告甲", &["受け入れ"]), one("報告乙", &["差し戻", "目印参"])],
    }));
    let unguarded = Unguarded::new("ACZに、WMHが控えから戻ったことを気付かせない")
        .fault(&[BY_PRODUCT], unseen)
        .fault(&["作業甲を作る"], wait)
        .falls(CHECKS[2], json!([first, []]))
        .falls(CHECKS[3], first);
    timed(Scenario::draft(
        "S8-acz-decisions-restored",
        &["IGK-7", "IGK-8"],
        title,
    ))
    .uses(&["wmh", "kbp", "acz"])
    .checks(&CHECKS)
    .unguarded(unguarded)
    .steps(steps)
}
