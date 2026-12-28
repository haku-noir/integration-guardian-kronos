//! ACZを落としている間に決まったことが、始め直した後に、待っている会話に一度だけ届くこと（IGK-7）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の11章「変化を入力にする」から書く。問いの確定は出した会話に、
//! 受入と差し戻しは作業した会話に、採用、差し戻し、却下は変更案を書いた会話に、わけを添えて届く。
//!
//! 守りを外すと、ACZにWMHとKBPの変化を読ませない。

use serde_json::{Value, json};

use crate::acz_deciding::{Deciding, asking, cli};
use crate::acz_linked::{actor, timed};
use crate::adoption::DRAFT;
use crate::plan::{Allowed, BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::sends::proposing;
use crate::trial::{Step, Trial};

const CHECKS: [&str; 2] = [
    "落とした間の決定が、待っている会話に一度ずつ届く",
    "始め直して入力を足しても、増えない",
];
/// 変更案の呼び名と、決め方と、わけ。
const PROPOSALS: [(&str, &str, &str); 3] = [
    ("案甲", "accept", ""),
    ("案乙", "return", "架空の訳の目印肆"),
    ("案丙", "reject", "架空の訳の目印伍"),
];
/// 作業の呼び名と、報告の呼び名と、決め方。
const TASKS: [(&str, &str, &str); 2] = [("甲", "報告甲", "accept"), ("乙", "報告乙", "return")];

fn steps(t: &Trial) -> Step<()> {
    let report = |n: &str| {
        let (task, input) = (format!("<作業{n}"), format!("報告{n}.json"));
        [
            cli("wmh", &["task", "take", &task]),
            cli("wmh", &["run", "start", &task]),
            cli("wmh", &["run", "report", &task, "--input", &input]),
        ]
    };
    let add = |name: &str| cli("kbp", &["proposal", "add", "--file", &format!("{name}.md")]);
    let works = [
        // 決めない問いを残し、ACZがWMHの変化を読み続けるようにする。
        ("問い", vec![asking("甲"), asking("乙")]),
        ("案", PROPOSALS.map(|(name, ..)| add(name)).to_vec()),
        ("報告", [report("甲"), report("乙")].concat()),
    ];
    let mut d = Deciding::open(t, &works)?;
    let admin = d.stage.admin.clone();
    for mark in ["甲", "乙"] {
        Deciding::question(t, &admin, "問い", mark)?;
    }
    for (name, ..) in PROPOSALS {
        let text = DRAFT.replace("title: 架空の知識", &format!("title: 架空の{name}"));
        t.plant(&format!("work/案/{name}.md"), &text)?;
    }
    let who = actor(&d.desk, "報告の担当", d.talk("報告")?)?;
    let mut tasks = vec![];
    for (mark, ..) in TASKS {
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
    let question = d.made("問い", 2)?;
    let question = d.named(&question[0], "問い甲")?;
    let proposals = d.made("案", 3)?;
    let mut drafts = vec![];
    for ((name, how, why), item) in PROPOSALS.into_iter().zip(&proposals) {
        let on = d.named(item, name)?;
        drafts.push((name, how, why, format!("{on}@1"), item["rev"].to_string()));
    }
    d.made("報告", 6)?;
    // 待っている対象を書き終えてから落とす。書き終えるまで、ACZは変化を読まない。
    d.read(&["wmh", "kbp"], 1)?;

    d.desk.kill()?;
    d.conclude("問い甲を確定", &question)?;
    for (name, how, why, on, rev) in &drafts {
        let input: Value = match why.is_empty() {
            true => json!({}),
            false => json!({ "reason": why }),
        };
        let words = ["proposal", how, on, "--expect", rev];
        d.decide("kbp", &format!("{name}を決める"), &words, input)?;
    }
    for ((mark, name, how), task) in TASKS.into_iter().zip(&tasks) {
        let item = d.shown("wmh", &format!("作業{mark}を開く"), task)?;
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
    d.desk.restart("決めた後に始め直す")?;
    d.read(&["wmh", "kbp"], 1)?;
    let call = d.desk.ended("届いた後", d.talk("案")?)?;
    let one = |on: &str, words: &[&str]| json!([[on], words]);
    let expected = json!({
        "問い": [one("問い甲", &["確定", "目印甲二"])],
        "案": [
            one("案丙", &["却下", "目印伍"]),
            one("案乙", &["差し戻", "目印肆"]),
            one("案甲", &["採用"]),
        ],
        "報告": [
            one("報告乙", &["差し戻", "目印参"]),
            one("報告甲", &["受け入れ"]),
        ],
    });
    t.check(CHECKS[0], &call, d.delivered()?, sorted(expected.clone()));
    d.desk.kill()?;
    d.desk.restart("もう一度始め直す")?;
    d.release("始め直した後")?;
    d.say("追い入力")?;
    d.read(&["wmh", "kbp"], 2)?;
    let call = d.desk.ended("足した後", d.talk("案")?)?;
    t.check(CHECKS[1], &call, d.delivered()?, sorted(expected));
    Ok(())
}

/// [`Deciding::delivered`] と同じ並びにする。
pub fn sorted(mut expected: Value) -> Value {
    let talks = expected.as_object_mut().into_iter().flatten();
    for (_, found) in talks {
        if let Some(found) = found.as_array_mut() {
            found.sort_by_cached_key(Value::to_string);
        }
    }
    expected
}

pub fn scenario() -> Scenario {
    let title = "落とした間の決定が、始め直した後に、待っている会話に一度ずつ届く";
    let unread = |name: &str, product: &str| {
        json!({"name": name, "product": product, "op": "changes", "contains": "--after",
               "do": "refuse", "code": "unavailable", "times": "all"})
    };
    let nothing = json!({"問い": [], "案": [], "報告": []});
    // 守りを外す前の比べ方に、進行役の呼び出しが1つ要る。結果は変えない。
    let wait = json!({"name": "起票を1ミリ秒待たせる", "product": "wmh", "op": "task add",
                      "do": "delay", "when": "call", "ms": 1});
    let unguarded = Unguarded::new("ACZに、WMHとKBPの変化を読ませない")
        .fault(&[BY_PRODUCT], unread("WMHの変化を読ませない", "wmh"))
        .fault(&[BY_PRODUCT], unread("KBPの変化を読ませない", "kbp"))
        .fault(&["作業甲を作る"], wait)
        .falls(CHECKS[0], nothing.clone())
        .falls(CHECKS[1], nothing);
    let written = Allowed {
        count: 3,
        ..proposing(BY_PRODUCT)
    };
    timed(Scenario::draft("S1-acz-decisions", &["IGK-7"], title))
        .allow(written)
        .uses(&["wmh", "kbp", "acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(steps)
}
