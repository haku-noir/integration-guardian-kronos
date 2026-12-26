//! 会話のプロバイダを、途中で替えるシナリオ（S1、S4）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の9章「プロバイダを替えるとき」と、約束の4章「後から `deny` に
//! 変わったとき」「会話の値」から書く。

use regex::Regex;
use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::{check_switch, ran_with, switch};
use crate::desk::{Desk, Talk, fine};
use crate::letters::{acz, launch, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::trial::{Step, Trial};

pub(crate) fn all() -> Vec<Scenario> {
    vec![round_trip()]
}

fn say(text: &str) -> Value {
    json!({"do": "say", "text": text})
}

/// 利用者が入力して、応答が終わるまで待つ。
pub(crate) fn talked(t: &Trial, desk: &Desk, label: &str, talk: &Talk, text: &str) -> Step<()> {
    fine(&desk.send(label, talk, &t.id(), text)?)?;
    desk.ended(&format!("{label}：応答が終わる"), talk)?;
    Ok(())
}

/// 入力の文ごとに、その中の番号付きの依頼、返答、連絡を、出た順に。どれもない文は除く。
fn numbered(texts: &Value) -> Step<Value> {
    let words = Regex::new("架空の[一二三四五]番の(依頼|返答|連絡)");
    let words = words.map_err(|e| format!("正規表現の誤り: {e}"))?;
    let each = list(texts).filter_map(Value::as_str).map(|text| {
        let found = words.find_iter(text).map(|one| one.as_str());
        found.collect::<Vec<&str>>()
    });
    Ok(json!(
        each.filter(|found| !found.is_empty()).collect::<Vec<_>>()
    ))
}

fn round_trip() -> Scenario {
    const CHECKS: [&str; 3] = [
        "確かめの返事の、送れないTurn",
        "codexに渡った依頼と返答",
        "claudeに渡った依頼と返答",
    ];
    const FIRST: [&str; 3] = ["架空の一番の依頼", "架空の一番の返答", "架空の二番の依頼"];
    let title =
        "送れないものがない会話を、Codexに替えて戻すと、離れていた間の分だけが、1回ずつ渡る";
    let unguarded = Unguarded::new("戻る切替を「やめる」にする")
        .fault(
            &["claudeに戻す"],
            json!({"name": "戻さない", "product": "desk", "do": "stay"}),
        )
        .falls(
            CHECKS[1],
            json!([
                FIRST,
                ["架空の三番の連絡"],
                ["架空の四番の依頼"],
                ["架空の五番の依頼"]
            ]),
        )
        .falls(CHECKS[2], json!([["架空の一番の依頼"]]));
    Scenario::draft("S1-acz-switch", &["IGK-1", "IGK-2"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(move |t| {
            let desk = Desk::open(t)?;
            desk.overlapping();
            let answers = |numbers: &[&str]| -> Vec<Vec<Value>> {
                let answer = |n: &&str| turn(&[say(&format!("架空の{n}番の返答"))]);
                numbers.iter().map(answer).collect()
            };
            let op = t.id();
            let notice = acz(&[
                "send",
                "--to",
                "<to",
                "--kind",
                "notice",
                "--body",
                "架空の三番の連絡",
                "--op",
                &op,
            ]);
            // 開いた順に、初めの会話、Codexに替えた後、連絡を送る会話、戻した後。
            let script = [
                launch(1, &answers(&["一"])),
                launch(2, &answers(&["二", "三", "四", "五"])),
                launch(3, &[turn(&[notice])]),
                launch(4, &answers(&["四", "五"])),
            ];
            let b = desk.talk("会話", "claude", &script.concat())?;
            let a = desk.beside("連絡を送る会話を作る", &b, "claude", None)?;
            t.plant("work/会話/to", b.id())?;

            talked(t, &desk, "一番を頼む", &b, "架空の一番の依頼")?;
            let (_, away) = check_switch(&desk, "codexの確かめ", &b, "codex", "")?;
            switch(t, &desk, "codexに替える", &b, &away, "go")?;
            talked(t, &desk, "二番を頼む", &b, "架空の二番の依頼")?;
            fine(&desk.send("連絡を頼む", &a, &t.id(), "架空の頼み")?)?;
            ran_with(&desk, "連絡を出す", &a, "架空の三番の連絡")?;
            desk.ended("連絡を受けた応答が終わる", &b)?;
            desk.ended("連絡を送った応答が終わる", &a)?;
            let (seen, back) = check_switch(&desk, "claudeの確かめ", &b, "claude", "")?;
            switch(t, &desk, "claudeに戻す", &b, &back, "go")?;
            talked(t, &desk, "四番を頼む", &b, "架空の四番の依頼")?;
            talked(t, &desk, "五番を頼む", &b, "架空の五番の依頼")?;

            let blocked = |seen: &Value| json!([seen["blocked"], seen["leave_out"]]);
            let nothing = json!([[], []]);
            t.check(
                CHECKS[0],
                &seen,
                json!([blocked(&away), blocked(&back)]),
                json!([nothing, nothing]),
            );
            let got = desk.got("届いた文", &b, |got| {
                got.to_string().contains("架空の五番の依頼")
            })?;
            let texts = got.reply()?;
            let expected = json!([FIRST, ["架空の三番の連絡"]]);
            t.check(CHECKS[1], &got, numbered(&texts["codex"])?, expected);
            let expected = json!([
                ["架空の一番の依頼"],
                [
                    "架空の二番の依頼",
                    "架空の二番の返答",
                    "架空の三番の連絡",
                    "架空の三番の返答",
                    "架空の四番の依頼"
                ],
                ["架空の五番の依頼"]
            ]);
            t.check(CHECKS[2], &got, numbered(&texts["claude"])?, expected);
            Ok(())
        })
}
