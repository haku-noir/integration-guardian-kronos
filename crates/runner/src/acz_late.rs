//! ACZをWMHとKBPにつないで、読ませた資料を後から `codex` に送れなくするシナリオ（S5）。
//!
//! 期待の値は、約束の4章「後から `deny` に変わったとき」と、ACZの `docs/DETAIL.md` の9章
//! 「後からたどれるようにする」「プロバイダを替えるとき」から書く。
//! 目印は、丙が知識の題、丁が文書の題、戊が文書の本文。

use serde_json::{Value, json};

use crate::acz_held::{deny, message, ran_with, read, reply, send, settle};
use crate::acz_linked::{link, timed, told};
use crate::acz_tighten::moved;
use crate::desk::{Talk, fine, idle};
use crate::letters::{launch, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::first;
use crate::trial::{Step, Trial};

pub(crate) fn all() -> Vec<Scenario> {
    vec![reached()]
}

const DOC: &str = "文書を置く";
const HIDE_DOC: &str = "文書を送れなくする";

/// エージェントが文書を読むコマンド。
fn show() -> Value {
    json!({"do": "run", "argv": ["wmh", "show", "<doc", "--json"]})
}

/// 利用者が、送れる文書を置く。返すのは、版のない参照。
fn placed(stage: &Stage) -> Step<String> {
    let ask = stage.person.ask("wmh", DOC, &["doc", "add"]);
    let input = json!({"title": "架空の文書 目印丁", "body": "架空の本文 目印戊"});
    first(&stage.change(ask.input(input))?, "doc")
}

/// 利用者が、文書を `codex` に送れなくする。
fn hide(stage: &Stage, doc: &str) -> Step<()> {
    let ask = stage.person.ask("wmh", HIDE_DOC, &["visibility", doc]);
    stage.change(ask.input(json!({"ai": deny()}))).map(drop)
}

/// 中継役で、送れない相手を書き替える行。
fn swapped(name: &str, product: &str, ai: Value) -> Value {
    json!({"name": name, "product": product, "op": "visibility", "do": "rewrite_call",
           "input": {"set": {"$.ai": ai}}})
}

const TRACED: [&str; 3] = [
    "厳しくした後の、次の応答",
    "文書を読んだTurnと、依頼で渡した先の、codexから見た値",
    "厳しくした後のchanges",
];

fn reached() -> Scenario {
    let title = "読んだ文書を後から送れなくすると、次の応答の前に止まり、渡した先も送れなくなる";
    let unguarded = Unguarded::new("厳しくしない")
        .fault(
            &[HIDE_DOC],
            swapped("厳しくしない", "wmh", json!({"all": "allow"})),
        )
        .falls(TRACED[0], json!([null, null]))
        .falls(TRACED[1], json!(["ok", "ok"]))
        .falls(TRACED[2], json!([]));
    timed(Scenario::draft("S5-acz-wmh", &["IGK-5"], title))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&TRACED)
        .unguarded(unguarded)
        .steps(traced)
}

/// 会話のTurnの参照。
fn turned(talk: &Talk, turn: usize) -> String {
    format!("acz:thread/{}#turn={turn}", talk.id())
}

fn traced(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let doc = placed(&stage)?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    // Wは、文書を読んでから、Cに依頼する。
    let asking = [show(), send(t, "to-c", "request", "架空の依頼")];
    let wait = json!({"do": "wait", "file": "msg"});
    let answer = [wait, reply(t, "msg", "架空の返事")];
    let script = [
        launch(1, &[turn(&[]), turn(&asking)]),
        launch(2, &[turn(&[]), turn(&answer)]),
    ];
    let w = desk.talk("会話", "codex", &script.concat())?;
    let talk = |label: &str, talk: &Talk, text: &str| -> Step<()> {
        fine(&desk.send(label, talk, &t.id(), text)?).map(drop)
    };
    desk.say("Wを始める", &w, "架空の始め", || Ok(true))?;
    desk.ended("Wの始めの応答が終わる", &w)?;
    let c = desk.beside("Cの会話を作る", &w, "codex", None)?;
    // 同じ文は作業場所で数えるので、Cは別の文で始める。
    desk.say("Cを始める", &c, "架空のCの始め", || Ok(true))?;
    desk.ended("Cの始めの応答が終わる", &c)?;
    t.plant("work/会話/doc", &doc)?;
    t.plant("work/会話/to-c", c.id())?;
    talk("Wに頼む", &w, "架空の読み物と依頼")?;
    let sent = ran_with(&desk, "Wの依頼の返事", &w, "架空の依頼")?;
    desk.ended("Wの依頼の応答が終わる", &w)?;
    t.plant("work/会話/msg", &message(&sent)?)?;
    // 返事がWに届いて、Wの応答が終わるまで待つ。
    let back = || {
        let inputs = crate::fake::by_provider(t.place, &w.folder);
        inputs.is_ok_and(|inputs| inputs.to_string().contains("架空の返事"))
    };
    desk.until("Wに返事が届く", &w.at, |now| back() && idle(now))?;
    desk.ended("Wの返事の応答が終わる", &w)?;
    desk.ended("Cの応答が終わる", &c)?;

    let start = read(t, "index", "位置を取る", &["changes"])?.reply()?;
    let position = start["data"]["position"].as_str();
    let position = position.ok_or_else(|| format!("位置がない: {start}"))?;
    hide(&stage, &doc)?;
    let next = |name: &str, on: &Talk| -> Step<(Value, crate::trial::Call)> {
        told(t, &desk, on, &format!("架空の{name}の次の頼み"), false)?;
        let (call, reason) = settle(&desk, &format!("厳しくした後の{name}"), on)?;
        Ok((reason, call))
    };
    let (at_w, _) = next("W", &w)?;
    let (at_c, call) = next("C", &c)?;
    let expected = json!(["confirm_send", "confirm_send"]);
    t.check(TRACED[0], &call, json!([at_w, at_c]), expected);

    let refs = [turned(&w, 2), turned(&c, 2)];
    let call = read(
        t,
        "ai:codex",
        "読んだTurnの値",
        &["resolve", &refs[0], &refs[1]],
    )?;
    let items = call.reply()?["data"]["items"].clone();
    let statuses = json!([items[0]["status"], items[1]["status"]]);
    t.check(TRACED[1], &call, statuses, json!(["withheld", "withheld"]));

    let talks = [("W", &w, 0), ("C", &c, 0)];
    let (call, found) = moved(t, "厳しくした知らせ", position, &talks, "")?;
    let found: Vec<Value> = found
        .iter()
        .map(|row| json!([row[0], row[1], row[2]]))
        .collect();
    let expected = json!([["C", "visibility", 2], ["W", "visibility", 2]]);
    t.check(TRACED[2], &call, json!(found), expected);
    Ok(())
}
