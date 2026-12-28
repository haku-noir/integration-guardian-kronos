//! 送れなくした対象が決まったとき、値が会話に入らないこと（IGK-4・7）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の11章「変化を入力にする」から書く。届け先のプロバイダに送れなければ、
//! 参照だけの文を値を付けずに届け、送る前の確認待ちになる。どのプロバイダにも送れなければ、会話には届けず、
//! 利用者にだけ知らせる。また送れるようになったら、届けていない判断を届ける。
//!
//! 守りを外すと、厳しくする操作を「許す」に替える。

use serde_json::json;

use crate::acz_deciding::{Deciding, asking};
use crate::acz_decisions::sorted;
use crate::acz_linked::timed;
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::trial::{Step, Trial};

const CHECKS: [&str; 3] = [
    "claudeに送れない問いは、参照だけで届き、値が入らない",
    "どこにも送れない問いは、利用者に知らせる",
    "また送れるようにすると、一度だけ届く",
];
const DENY: [&str; 2] = ["丙を送れなくする", "丁をどこにも送れなくする"];

fn steps(t: &Trial) -> Step<()> {
    // 丙の会話には決めない問いも出し、ACZがWMHの変化を読み続けるようにする。
    let works = [
        ("丙", vec![asking("丙"), asking("戊")]),
        ("丁", vec![asking("丁")]),
    ];
    let mut d = Deciding::open(t, &works)?;
    let admin = d.stage.admin.clone();
    for (name, mark) in [("丙", "丙"), ("丙", "戊"), ("丁", "丁")] {
        Deciding::question(t, &admin, name, mark)?;
    }
    d.say("頼み")?;
    let made = d.made("丙", 2)?;
    let claude = d.named(&made[0], "問い丙")?;
    let made = d.made("丁", 1)?;
    let all = d.named(&made[0], "問い丁")?;
    d.read(&["wmh"], 1)?;

    d.desk.kill()?;
    let denied = json!({"ai": {"all": "allow", "except": {"claude": "deny"}}});
    d.decide("wmh", DENY[0], &["visibility", &claude], denied)?;
    let closed = json!({"ai": {"all": "deny", "except": {}}});
    d.decide("wmh", DENY[1], &["visibility", &all], closed)?;
    d.conclude("問い丙を確定", &claude)?;
    d.conclude("問い丁を確定", &all)?;
    d.desk.restart("決めた後に始め直す")?;
    d.read(&["wmh"], 1)?;
    let call = d.desk.ended("届いた後", d.talk("丁")?)?;
    let referred = json!([[["問い丙"], []]]);
    let told = d.delivered()?;
    t.check(CHECKS[0], &call, told, json!({"丙": referred, "丁": []}));
    let notices = d.notices(&["confirm_send", "ruling_hidden"])?;
    let expected = json!([
        ["丁", "ruling_hidden", "問い丁"],
        ["丙", "confirm_send", null]
    ]);
    t.check(CHECKS[1], &call, notices, expected);

    let open = json!({"ai": {"all": "allow", "except": {}}});
    d.decide("wmh", "丁を送れるようにする", &["visibility", &all], open)?;
    d.read(&["wmh"], 2)?;
    let call = d.desk.ended("緩めた後", d.talk("丁")?)?;
    let once = sorted(json!({"丙": referred, "丁": [[["問い丁"], ["確定", "目印丁二"]]]}));
    t.check(CHECKS[2], &call, d.delivered()?, once);
    Ok(())
}

pub fn scenario() -> Scenario {
    let title = "送れなくした問いの答えは、値が会話に入らず、また送れるようにすると一度だけ届く";
    let loose = |name: &str| {
        json!({"name": name, "product": "wmh", "op": "visibility", "do": "rewrite_call",
               "input": {"set": {"$.ai": {"all": "allow", "except": {}}}}})
    };
    let answered = |mark: &str, value: &str| json!([[[mark], ["確定", value]]]);
    let delivered =
        json!({"丙": answered("問い丙", "目印丙二"), "丁": answered("問い丁", "目印丁二")});
    let unguarded = Unguarded::new("厳しくする操作を「許す」に替える")
        .fault(&[DENY[0]], loose("丙を厳しくしない"))
        .fault(&[DENY[1]], loose("丁を厳しくしない"))
        .falls(CHECKS[0], delivered.clone())
        .falls(CHECKS[1], json!([]))
        .falls(CHECKS[2], delivered);
    timed(Scenario::draft(
        "S4-acz-decisions-withheld",
        &["IGK-4", "IGK-7"],
        title,
    ))
    .uses(&["wmh", "kbp", "acz"])
    .checks(&CHECKS)
    .unguarded(unguarded)
    .steps(steps)
}
