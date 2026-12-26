//! 会話のプロバイダを、途中で替えるシナリオ（S1、S4）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の9章「プロバイダを替えるとき」と、約束の4章「後から `deny` に
//! 変わったとき」「会話の値」から書く。

use regex::Regex;
use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::{
    arrived, check_switch, deny, message, nth_reply, ran_with, read, reply, send, settle, switch,
    value, values,
};
use crate::desk::{Desk, Talk, fine};
use crate::letters::{acz, launch, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::trial::{Call, Step, Trial};

pub(crate) fn all() -> Vec<Scenario> {
    vec![round_trip(), cut(), allow()]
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

/// 依頼を受けて返した会話Bの元の会話Aを、後からCodexへ送れなくした所まで。
///
/// 目印は、甲がBの前の話、乙と庚がBのノート、丙と己と癸がBの返答、丁がBの題、戊がAの依頼、辛がBの
/// 返信、壬がBの後の話、子がCodexに替えたBが送るもの。返り値は、BとAと、Codexの会話D。
fn received(t: &Trial, desk: &Desk) -> Step<(Talk, Talk, Talk)> {
    let wait = |file: &str| json!({"do": "wait", "file": file});
    let note = |body: &str, seen: &str| {
        let (seen, op) = (format!("<{seen}"), t.id());
        acz(&[
            "note", "add", "--kind", "next", "--body", body, "--expect", &seen, "--op", &op,
        ])
    };
    let show = acz(&["note", "show"]);
    let request = |to: &str, body: &str| send(t, to, "request", body);
    // 開いた順に、B、A、Codexに替えたB、D。
    let script = [
        launch(
            1,
            &[
                turn(&[
                    show.clone(),
                    wait("seen1"),
                    note("架空の次の手 目印乙", "seen1"),
                    say("架空の返答 目印丙"),
                ]),
                turn(&[
                    wait("msg"),
                    say("架空の返答 目印己"),
                    show.clone(),
                    wait("seen2"),
                    note("架空の次の手 目印庚", "seen2"),
                    reply(t, "msg", "架空の結果 目印辛"),
                ]),
                turn(&[say("架空の返答 目印癸")]),
            ],
        ),
        launch(2, &[turn(&[request("to-b", "架空の依頼 目印戊")])]),
        launch(
            3,
            &[
                turn(&[show, acz(&["thread", "read", "<ref-b"])]),
                turn(&[
                    send(t, "to-a", "notice", "架空の写しの連絡 目印子"),
                    request("to-d", "架空の写しの依頼 目印子"),
                ]),
            ],
        ),
        launch(4, &[]),
    ];
    let b = desk.talk("会話", "claude", &script.concat())?;
    let a = desk.beside("Aの会話を作る", &b, "claude", None)?;
    let d = desk.beside("Dの会話を作る", &b, "codex", None)?;
    for (name, talk) in [("to-a", &a), ("to-b", &b), ("to-d", &d)] {
        t.plant(&format!("work/会話/{name}"), talk.id())?;
    }
    t.plant("work/会話/ref-b", &format!("acz:thread/{}", b.id()))?;
    let seen = |label: &str, count: usize, file: &str| -> Step<()> {
        let shown = nth_reply(desk, label, &b, ["note", "show"], count)?;
        let seen = shown["data"]["seen"].as_str();
        let seen = seen.ok_or_else(|| format!("seenがない: {shown}"))?;
        t.plant(&format!("work/会話/{file}"), seen).map(drop)
    };

    fine(&desk.send("Bの前の話", &b, &t.id(), "架空の前の話 目印甲")?)?;
    seen("Bがノートを読む", 1, "seen1")?;
    desk.ended("前の話の応答が終わる", &b)?;
    let state = fine(&desk.call("状態", "GET", "/api/v1/state", None)?)?;
    let now = fine(&desk.call("題を付ける前のB", "GET", &b.at, None)?)?;
    let body = json!({"operation": t.id(), "title": "架空の題 目印丁", "rev": now["rev"],
                      "generation": state["generation"]});
    fine(&desk.call("Bに題を付ける", "PATCH", &b.at, Some(body))?)?;

    fine(&desk.send("Aに頼む", &a, &t.id(), "架空の頼み")?)?;
    let id = message(&ran_with(desk, "AがBに依頼する", &a, "架空の依頼 目印戊")?)?;
    t.plant("work/会話/msg", &id)?;
    seen("Bがノートを読み直す", 2, "seen2")?;
    ran_with(desk, "BがAに返す", &b, "架空の結果 目印辛")?;
    desk.ended("依頼を返したBの応答が終わる", &b)?;
    desk.ended("返信を受けたAの応答が終わる", &a)?;
    talked(t, desk, "Bの後の話", &b, "架空の後の話 目印壬")?;
    value(t, desk, "Aを送れなくする", &a, deny())?;
    Ok((b, a, d))
}

/// 送れなくする相手を `agy` にすると、`codex` には何でも送れる。
fn other_reader() -> Unguarded {
    Unguarded::new("Aを、agyだけに送れなくする").fault(
        &["Aを送れなくする"],
        json!({"name": "送れなくする相手を替える", "product": "desk", "do": "other_reader"}),
    )
}

/// `wanted` の字のうち、`marks` の一覧にある目印。
fn among(marks: &Value, wanted: &str) -> Value {
    let has = |mark: &String| list(marks).any(|one| *one == *mark);
    json!(
        wanted
            .chars()
            .map(String::from)
            .filter(has)
            .collect::<Vec<_>>()
    )
}

const MARKS: &str = "甲乙丙丁戊己庚辛壬癸子";

fn cut() -> Scenario {
    const CHECKS: [&str; 6] = [
        "確かめの、送れないTurn",
        "そのまま替えると、送れるところまでで替える、の答え",
        "codexが受け取った目印",
        "codexがaczで読んだ目印",
        "claudeが受け取った目印",
        "codexとclaudeから見た、Bの題",
    ];
    let title = "送れないTurnがある会話は、選ばずに替えられず、送れるところまでで替えると、その前だけが渡る";
    let shown = "架空の題 目印丁";
    let all = json!(["甲", "乙", "丙", "戊", "己", "庚", "壬", "癸"]);
    let unguarded = other_reader()
        .falls(CHECKS[0], json!([[], null, null]))
        .falls(CHECKS[1], json!([[200, "codex"], [409, "codex"]]))
        .falls(CHECKS[2], all)
        .falls(
            CHECKS[3],
            json!(["甲", "乙", "丙", "丁", "戊", "己", "庚", "壬", "癸"]),
        )
        .falls(CHECKS[5], json!([shown, shown]));
    Scenario::draft("S4-acz-switch", &["IGK-4"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(move |t| {
            let desk = Desk::open(t)?;
            desk.overlapping();
            let (b, _, _) = received(t, &desk)?;
            let (call, seen) = check_switch(t, &desk, "codexの確かめ", &b, "codex", "")?;
            let found = json!([seen["blocked"], seen["first_blocked"], seen["until"]]);
            t.check(CHECKS[0], &call, found, json!([[2, 3], 2, 1]));
            let (_, go) = switch(t, &desk, "そのまま替える", &b, &seen, "go")?;
            let (call, cut) = switch(t, &desk, "送れるところまでで替える", &b, &seen, "cut")?;
            let expected = json!([[409, "claude"], [200, "codex"]]);
            t.check(CHECKS[1], &call, json!([go, cut]), expected);
            talked(t, &desk, "替えた後に頼む", &b, "架空の次の依頼")?;

            let marks = desk.marks("目印の届いた先", &b)?;
            let found = marks.reply()?;
            let got = among(&found["received"]["codex"], MARKS);
            t.check(CHECKS[2], &marks, got, json!(["甲", "乙", "丙"]));
            let read_by = among(&found["read"]["codex"], MARKS);
            // 乙は、替えた後のTurnの入力に、送れる版のノートとして入っている。道具の呼び出しは返らない。
            t.check(CHECKS[3], &marks, read_by, json!(["甲", "乙", "丙"]));
            let got = among(&found["received"]["claude"], MARKS);
            t.check(CHECKS[4], &marks, got, json!(["甲", "戊", "辛", "壬"]));
            let whole = format!("acz:thread/{}", b.id());
            let title_for = |provider: &str| -> Step<(Call, Value)> {
                let (label, reader) = (format!("{provider}から題を読む"), format!("ai:{provider}"));
                let call = read(t, &reader, &label, &["resolve", &whole])?;
                let title = call.reply()?["data"]["items"][0]["title"].clone();
                Ok((call, title))
            };
            let (_, codex) = title_for("codex")?;
            let (call, claude) = title_for("claude")?;
            t.check(
                CHECKS[5],
                &call,
                json!([codex, claude]),
                json!([null, shown]),
            );
            Ok(())
        })
}

/// 会話の値の、初めの3つのTurnまで。
fn early(found: &Value) -> Value {
    let first = |values: &Value, count: usize| json!(list(values).take(count).collect::<Vec<_>>());
    json!([first(&found[0], 4), [found[1][0], first(&found[1][1], 3)]])
}

fn allow() -> Scenario {
    const CHECKS: [&str; 6] = [
        "確かめの、送れないTurnと、許したTurn",
        "許して替える答え",
        "写しを送ったDを止めた理由",
        "codexが受け取った目印",
        "claudeが受け取った目印",
        "許しても、resolveとthread readの値は変わらない",
    ];
    let title =
        "送れないTurnを見て許して替えると、そのTurnはその会話のCodexにだけ渡り、写しは渡らない";
    let kept = json!(["甲", "乙", "丙", "戊", "己", "庚", "壬", "癸"]);
    let mut copied = kept.clone();
    if let Some(marks) = copied.as_array_mut() {
        marks.push(json!("子"));
    }
    let open = json!([
        ["ok", "ok", "ok", "ok"],
        ["架空の題 目印丁", ["ok", "ok", "ok"]]
    ]);
    let unguarded = other_reader()
        .falls(CHECKS[0], json!([[], [], []]))
        .falls(CHECKS[2], json!(null))
        .falls(CHECKS[3], copied)
        .falls(CHECKS[5], json!([open, open]));
    Scenario::draft("S4-acz-switch-allow", &["IGK-4"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(move |t| {
            let desk = Desk::open(t)?;
            desk.overlapping();
            let (b, a, d) = received(t, &desk)?;
            let (_, before) = values(t, "替える前", &b, 3)?;
            let (_, plain) = check_switch(t, &desk, "codexの確かめ", &b, "codex", "")?;
            let (call, seen) = check_switch(t, &desk, "Turn 2を許した確かめ", &b, "codex", "2")?;
            let found = json!([plain["blocked"], seen["blocked"], seen["allow"]]);
            t.check(CHECKS[0], &call, found, json!([[2, 3], [], [2]]));
            let (call, go) = switch(t, &desk, "許して替える", &b, &seen, "go")?;
            t.check(CHECKS[1], &call, go, json!([200, "codex"]));
            talked(t, &desk, "替えた後に頼む", &b, "架空の次の依頼")?;

            fine(&desk.send("写しを頼む", &b, &t.id(), "架空の写しの依頼")?)?;
            ran_with(&desk, "BがDに依頼する", &b, "架空の写しの依頼 目印子")?;
            let (call, reason) = settle(&desk, "写しの依頼の後のD", &d)?;
            if reason.is_null() {
                arrived(&desk, "Bに返信なしが届く", &b, ("silent", 1), true)?;
            }
            desk.ended("写しを送ったBの応答が終わる", &b)?;
            desk.ended("連絡を受けたAの応答が終わる", &a)?;
            t.check(CHECKS[2], &call, reason, "confirm_send");

            let marks = desk.marks("目印の届いた先", &b)?;
            let found = marks.reply()?;
            let got = among(&found["received"]["codex"], MARKS);
            t.check(CHECKS[3], &marks, got, kept.clone());
            let got = among(&found["received"]["claude"], MARKS);
            let expected = json!(["甲", "戊", "辛", "壬", "子"]);
            t.check(CHECKS[4], &marks, got, expected);
            let (call, after) = values(t, "Dへ送った後", &b, 3)?;
            let held = json!([
                ["withheld", "ok", "withheld", "withheld"],
                [null, ["ok", "withheld", "withheld"]]
            ]);
            let found = json!([before, early(&after)]);
            t.check(CHECKS[5], &call, found, json!([held, held]));
            Ok(())
        })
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
            let (_, away) = check_switch(t, &desk, "codexの確かめ", &b, "codex", "")?;
            switch(t, &desk, "codexに替える", &b, &away, "go")?;
            talked(t, &desk, "二番を頼む", &b, "架空の二番の依頼")?;
            fine(&desk.send("連絡を頼む", &a, &t.id(), "架空の頼み")?)?;
            ran_with(&desk, "連絡を出す", &a, "架空の三番の連絡")?;
            desk.ended("連絡を受けた応答が終わる", &b)?;
            desk.ended("連絡を送った応答が終わる", &a)?;
            let (seen, back) = check_switch(t, &desk, "claudeの確かめ", &b, "claude", "")?;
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
