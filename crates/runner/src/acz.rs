//! ACZだけのシナリオ。本物のサーバーを、画面が使う口で動かし、偽のプロバイダに届いたものを数える。
//!
//! 期待の値は、約束（`COMMON-CONTRACT.md` の3章と8章）と、ACZの `docs/DESIGN.md`、`docs/DETAIL.md` から書く。

use serde_json::{Value, json};

use crate::actor::list;
use crate::desk::{Desk, Talk, fine};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::trial::{Call, Step};

pub fn all() -> Vec<Scenario> {
    vec![input_resent()]
}

const TEXT: &str = "架空の一覧を作る";

/// 口の返事にある、変わった対象の参照。
fn made(reply: &Value) -> &Value {
    &reply["items"][0]["ref"]
}

/// Turnごとの、番号、状態、終わったわけ、入力の文。
fn turns(desk: &Desk, label: &str, talk: &Talk) -> Step<(Call, Value)> {
    let call = desk.call(label, "GET", &format!("{}/turns", talk.at), None)?;
    let reply = fine(&call)?;
    if reply["more"] != false {
        return Err(format!("Turnの一覧に、続きがある: {reply}"));
    }
    let texts = |turn: &Value| -> Vec<Value> {
        let inputs = list(&turn["inputs"]);
        inputs.map(|input| input["body"].clone()).collect()
    };
    let turn = |turn: &Value| json!([turn["number"], turn["state"], turn["why"], texts(turn)]);
    let turns = list(&reply["turns"]).map(turn).collect();
    Ok((call, turns))
}

/// 入力の返事が届かず、応答の途中と、終わった後に、同じ操作IDで送り直す（ACZ-2、ACZ-56）。
fn input_resent() -> Scenario {
    const CHECKS: [&str; 4] = [
        "送り直しの答え",
        "終わった後の送り直しの答え",
        "プロバイダに届いた入力",
        "Turnの一覧",
    ];
    let title = "入力の返事が届かず、応答の途中と、終わった後に、同じ操作IDで送り直す";
    let done = |number| json!([number, "completed", null, [TEXT]]);
    let unguarded = Unguarded::new("送り直しの操作IDを新しくする")
        .fault(
            &["送り直し"],
            json!({"name": "操作IDを作り直す", "product": "desk", "do": "new_op"}),
        )
        .falls(CHECKS[0], json!([false, false]))
        .falls(CHECKS[2], json!([[TEXT, TEXT]]))
        .falls(CHECKS[3], json!([done(1), done(2)]));
    Scenario::draft("S7-acz-input", &["IGK-3"], title)
        .uses(&["acz"])
        .fault(
            &["1回目"],
            json!({"name": "返事を捨てる", "product": "desk", "do": "drop_reply"}),
        )
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(move |t| {
            let desk = Desk::open(t)?;
            let round = |text: &str| {
                let say = json!({"do": "say", "text": text});
                let wait = json!({"do": "wait", "file": "go"});
                [
                    json!({"do": "await_input"}),
                    json!({"do": "ack"}),
                    wait,
                    say,
                    json!({"do": "complete"}),
                ]
            };
            let script = [round("一つめ"), round("二つめ"), round("三つめ")].concat();
            let talk = desk.talk("会話", "claude", &script)?;
            let op = t.id();
            let first = desk.send("1回目", &talk, &op, TEXT)?;
            let first = made(&first.real_reply()?).clone();
            // 待っている間に送り直すと、守りを外したときに、1つのTurnにまとまることがある。
            desk.heard("1回目が届く", &talk, |heard| *heard == json!([[TEXT]]))?;
            let again = |label: &str, check: &str| -> Step<()> {
                let call = desk.send(label, &talk, &op, TEXT)?;
                let reply = fine(&call)?;
                let same = json!([reply["again"], *made(&reply) == first]);
                t.check(check, &call, same, json!([true, true]));
                Ok(())
            };
            again("送り直し", CHECKS[0])?;
            t.put(&talk.folder, "go")?;
            desk.ended("応答の終わり", &talk)?;
            again("終わった後の送り直し", CHECKS[1])?;
            desk.ended("送り直した後の終わり", &talk)?;
            let heard = desk.heard("届いた入力", &talk, |_| true)?;
            t.check(CHECKS[2], &heard, heard.reply()?, json!([[TEXT]]));
            let (call, turns) = turns(&desk, "Turnを読む", &talk)?;
            t.check(CHECKS[3], &call, turns, json!([done(1)]));
            Ok(())
        })
}
