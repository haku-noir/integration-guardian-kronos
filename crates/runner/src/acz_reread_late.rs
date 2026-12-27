//! ACZがTurnの準備で、変わった値を開き直し終えられなかったときに、エージェントと利用者に知らせること
//! （IGK-4・8）。
//!
//! 期待の値は、約束の4章「AIに渡す直前に、公開範囲と消去の変化を最後まで読む」と、ACZの
//! `docs/DETAIL.md` の11章「値の読み直し」から書く。会話Eが文書を読んで投入を書き、利用者が文書を
//! `codex` に送れなくする。中継役で、ACZがその文書を開き直す呼び出しだけを、打ち切られるまで待たせて、
//! 新しい `codex` の会話Fを始める。目印は、丁が文書の題、戊が本文。
//!
//! 守りを外すと、待たせない。ACZの準備の待ちは、どちらも延ばしておく。待たせない流れが、混んだPCで
//! 間に合わなくならないように。打ち切りは10秒なので、待たせた呼び出しは、間に合わない。

use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_down::has_time;
use crate::acz_held::{deny, read};
use crate::acz_linked::{actor, latest, link, roomy};
use crate::acz_origin::unhurried;
use crate::desk::{Desk, fine};
use crate::kbp_reading::{delivering, item, patient, replied, run, status};
use crate::letters::turn;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::first;
use crate::trial::{Step, Trial};

const DOC: &str = "文書を置く";
const HIDE: &str = "文書を送れなくする";
/// 中継役の行の印。文書の参照を入れている間だけ、待たせる。
const SLOW: &str = "<開き直しを待たせる>";
const LINE: &str = "codexに渡した文の、WMHの変化の行と、文書の名指し";
const TOLD: &str = "1回目と2回目の応答の後に増えた、WMHの知らせ";
const AFTER: &str = "遅れをやめると、画面を開かずに読み終え、codexにEの分が出ない";

pub fn scenario() -> Scenario {
    let slow = json!({"name": "開き直しを待たせる", "product": "wmh", "op": "resolve",
        "contains": SLOW, "do": "delay", "when": "call", "ms": 30000, "times": "all"});
    let paused = json!({"name": "送れなくするのを1ミリ秒待たせる", "product": "wmh",
        "op": "visibility", "do": "delay", "when": "call", "ms": 1});
    let unguarded = Unguarded::new("開き直しを待たせない")
        .without("開き直しを待たせる")
        .fault(&[HIDE], paused)
        .falls(LINE, json!([[], []]))
        .falls(TOLD, json!([0, 0, null]));
    let title =
        "変わった値の開き直しが間に合わなければ、エージェントと利用者に知らせて、読み続ける";
    delivering(Scenario::draft("S6-acz-late", &["IGK-4", "IGK-8"], title))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&[LINE, TOLD, AFTER])
        .fault(&[BY_PRODUCT], slow)
        .unguarded(unguarded)
        .steps(steps)
}

/// WMHの開き直しが間に合わなかった知らせの中身。新しい順。混んで打ち切られた、ほかの知らせは数えない。
fn late(desk: &Desk) -> Step<Vec<Value>> {
    let shown = desk.peek("/api/v1/notices")?;
    let ours = |one: &&Value| one["kind"] == "values_late" && one["body"]["product"] == "wmh";
    let found = list(&shown["notices"]).filter(ours);
    Ok(found.map(|one| one["body"].clone()).collect())
}

/// 渡した文の行の、時刻を `<時刻>` にする。形が違えば、そのまま返す。
fn untimed(line: &str) -> String {
    let parts = line
        .split_once("を、")
        .and_then(|(head, rest)| rest.split_once(" の後、").map(|parts| (head, parts)));
    match parts {
        Some((head, (at, tail))) if at.len() <= 30 && has_time(at) => {
            format!("{head}を、<時刻> の後、{tail}")
        }
        _ => line.to_owned(),
    }
}

/// ACZが文書を開き直した答えを、`before` より多く受け取るまで、中継役の記録だけを見て待つ。画面の口は
/// 呼ばない。ACZは、間を延ばしながら、長くても60秒ごとに読み続ける。
fn reread(t: &Trial, doc: &str, before: usize) -> Step<bool> {
    let end = Instant::now() + Duration::from_secs(180);
    while t.opened("wmh", "resolve", doc)?.1 <= before {
        if Instant::now() >= end {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(500));
    }
    Ok(true)
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let ask = stage.person.ask("wmh", DOC, &["doc", "add"]);
    let input = json!({"title": "架空の文書 目印丁", "body": "架空の本文 目印戊"});
    let doc = first(&stage.change(ask.input(input))?, "doc")?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    patient(t, "")?;
    unhurried(t, &desk)?;
    let reading = [
        run(&["wmh", "show", "<doc"]),
        run(&["kbp", "capture", "--input", "cap.json"]),
    ];
    let script = [
        roomy(1, &[turn(&reading)]),
        roomy(2, &[turn(&[]), turn(&[])]),
    ];
    let e = desk.talk("会話", "claude", &script.concat())?;
    actor(&desk, "Eの担当", &e)?;
    t.plant("work/会話/doc", &doc)?;
    let body = json!({"body": "架空の投入"});
    t.plant("work/会話/cap.json", &body.to_string())?;
    fine(&desk.send("Eに頼む", &e, &t.id(), "架空の読み物")?)?;
    desk.ended("Eの応答が終わる", &e)?;
    let entry = item(&replied(t, "会話", "capture")?).0;
    let f = desk.beside("Fの会話を作る", &e, "codex", None)?;
    // 担当の登録は裏で進むので、厳しくする前に待ち、守りを外す前の記録をそろえる。
    actor(&desk, "Fの担当", &f)?;

    t.mark(SLOW, Some(&doc))?;
    let ask = stage.person.ask("wmh", HIDE, &["visibility", &doc]);
    stage.change(ask.input(json!({"ai": deny()})))?;
    let answered = t.opened("wmh", "resolve", &doc)?.1;
    let before = late(&desk)?.len();
    let mut turns = Vec::new();
    for text in ["架空のFの頼み", "架空のFの次の頼み"] {
        desk.say(text, &f, text, || Ok(latest(t, &f, text)?.is_some()))?;
        let ended = desk.ended(&format!("{text}の応答が終わる"), &f)?;
        turns.push((ended, late(&desk)?));
    }
    let input = latest(t, &f, "架空のFの頼み")?.ok_or("Fに届いた文がない")?;
    let lines: Vec<String> = input
        .lines()
        .filter(|line| line.starts_with("WMHの公開範囲の変化"))
        .map(untimed)
        .collect();
    let named: Vec<&str> = [doc.as_str(), "目印丁", "目印戊"]
        .into_iter()
        .filter(|word| input.contains(word))
        .collect();
    let line = "WMHの公開範囲の変化を、<時刻> の後、確かめ直せていない。";
    t.check(
        LINE,
        &turns[0].0,
        json!([lines, named]),
        json!([[line], []]),
    );
    let new = |seen: &[Value]| seen.len().saturating_sub(before);
    let told = turns[0].1.first().filter(|_| new(&turns[0].1) > 0);
    let told = told.map(|body| {
        let timed = body["checked_at"].as_str().is_some_and(has_time);
        json!([body["product"], timed, body["count"]])
    });
    let found = json!([new(&turns[0].1), new(&turns[1].1), told]);
    t.check(TOLD, &turns[1].0, found, json!([1, 1, ["wmh", true, 1]]));

    t.mark(SLOW, None)?;
    let done = reread(t, &doc, answered)?;
    if done {
        // 答えを受け取ってから、値を保存するまでを待つ。
        let hidden = |now: &Value| now["whole"]["except"]["codex"] == "deny";
        desk.settled("Eの値が厳しくなる", &format!("{}/value", e.at), hidden)?;
    }
    let turn = format!("acz:thread/{}#turn=1", e.id());
    let resolved = read(t, "ai:codex", "Eの応答の値", &["resolve", &turn])?;
    let value = resolved.reply()?["data"]["items"][0]["status"].clone();
    let agent = t.agent("codex", &stage.lead)?;
    let shown = agent.ask("kbp", "Eの投入をcodexが見る", &["show", &entry]);
    let shown = shown.run()?;
    let found = json!([done, value, status(&shown.reply()?)]);
    t.check(AFTER, &shown, found, json!([true, "withheld", "withheld"]));
    Ok(())
}

#[test]
fn only_the_time_in_the_line_is_hidden() {
    let at = "2030-04-01T10:20:00.000Z";
    let line = format!("WMHの変化を、{at} の後、確かめ直せていない。");
    assert_eq!(
        untimed(&line),
        "WMHの変化を、<時刻> の後、確かめ直せていない。"
    );
    // 時刻のほかのものが挟まれば、そのまま比べる。
    let named = format!("WMHの変化を、wmh:doc/架空（{at}） の後、確かめ直せていない。");
    assert_eq!(untimed(&named), named);
}
