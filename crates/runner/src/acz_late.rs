//! ACZをWMHとKBPにつないで、読ませた資料を後から `codex` に送れなくするシナリオ（S5）。
//!
//! 期待の値は、約束の4章「後から `deny` に変わったとき」と、ACZの `docs/DETAIL.md` の9章
//! 「後からたどれるようにする」「プロバイダを替えるとき」から書く。
//! 目印は、丙が知識の題、丁が文書の題、戊が文書の本文。

use std::cell::Cell;

use serde_json::{Value, json};

use crate::acz_held::{check_switch, deny, message, ran_with, read, reply, send, settle, switch};
use crate::acz_linked::{knowledge, latest, link, roomy, timed, told};
use crate::acz_tighten::moved;
use crate::desk::{Desk, Talk, fine, idle};
use crate::letters::{launch, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{first, proposing};
use crate::trial::{Call, Step, Trial};

pub(crate) fn all() -> Vec<Scenario> {
    vec![reached(), reopened()]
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
        roomy(1, &[turn(&[]), turn(&asking)]),
        roomy(2, &[turn(&[]), turn(&answer)]),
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
        reopened_next(t, &desk, on, &doc, &format!("架空の{name}の次の頼み"))?;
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

/// 開き直さないと見極めるまでに、送る回数。
const TRIES: usize = 6;

/// 次の頼みを送り、ACZが文書を開き直した答えを受け取った回まで待つ。2秒に間に合わなければ、ACZは
/// 最後に確かめた値で進んでよいので、その回は数えずに送り直す。1回も開き直さなければ、そのまま確かめる。
fn reopened_next(t: &Trial, desk: &Desk, talk: &Talk, doc: &str, text: &str) -> Step<()> {
    let count = || t.opened("wmh", "resolve", doc);
    let (asked, replied) = count()?;
    let tried = Cell::new(0);
    desk.say(text, talk, text, || {
        tried.set(tried.get() + 1);
        let now = count()?;
        Ok(now.1 > replied || (now.0 == asked && tried.get() >= TRIES))
    })
}

const REOPENED: [&str; 4] = [
    "読んだ参照が、渡したものの一覧に開いたものとして残る",
    "切替の確かめが示す、codexに送れないTurn",
    "選ばずに替える",
    "替えた後に、Codexに届いた目印",
];
const HIDE_KNOWLEDGE: &str = "知識を送れなくする";

fn reopened() -> Scenario {
    let title = "読んだ文書と知識を後から送れなくすると、codexへの切替は手前で止まる";
    let agy = json!({"all": "allow", "except": {"agy": "deny"}});
    let unguarded = Unguarded::new("文書と知識を、codexでなくagyに送れなくする")
        .fault(
            &[HIDE_DOC],
            swapped("文書の相手を替える", "wmh", agy.clone()),
        )
        .fault(&[HIDE_KNOWLEDGE], swapped("知識の相手を替える", "kbp", agy))
        .falls(REOPENED[1], json!([[], []]))
        .falls(REOPENED[2], json!([[200, "codex"], [200, "codex"]]))
        .falls(REOPENED[3], json!([[true, ["丁", "戊"]], [true, ["丙"]]]));
    timed(Scenario::draft("S5-acz-reopen", &["IGK-4"], title))
        .allow(proposing("知識丙の案"))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&REOPENED)
        .unguarded(unguarded)
        .steps(switched)
}

/// 切替の前と後。Yは文書を、Zは知識を読んだClaudeの会話。
fn switched(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let doc = placed(&stage)?;
    let known = knowledge(&stage, "丙", "架空の家計の知識 目印丙", "家計", "normal")?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    let say = |text: &str| json!({"do": "say", "text": text});
    let open = json!({"do": "run", "argv": ["kbp", "open", "<know", "--json"]});
    let cited = [show(), say("架空の要約 目印丁 目印戊")];
    let script = [
        launch(1, &[turn(&cited)]),
        launch(2, &[turn(&[open, say("架空の要約 目印丙")])]),
        launch(3, &[turn(&[])]),
        launch(4, &[turn(&[])]),
    ];
    let y = desk.talk("会話", "claude", &script.concat())?;
    let z = desk.beside("Zの会話を作る", &y, "claude", None)?;
    t.plant("work/会話/doc", &doc)?;
    t.plant("work/会話/know", &known)?;
    let talks = [("Y", &y, &doc), ("Z", &z, &known)];
    let mut opened = Vec::new();
    for (name, talk, on) in talks {
        desk.say(name, talk, "架空の読み物", || Ok(true))?;
        desk.ended(&format!("{name}の応答が終わる"), talk)?;
        let path = format!("{}/turns/1/given", talk.at);
        let given = desk.call(&format!("{name}に渡したもの"), "GET", &path, None)?;
        let items = fine(&given)?["items"].clone();
        let hit = |item: &&Value| {
            let named = item["ref"]
                .as_str()
                .is_some_and(|r| r.starts_with(on.as_str()));
            item["how"] == "opened" && named
        };
        opened.push(crate::actor::list(&items).filter(hit).count());
    }
    let last = desk.marks("読んだ会話の目印", &y)?;
    t.check(REOPENED[0], &last, json!(opened), json!([1, 1]));
    hide(&stage, &doc)?;
    let ask = stage
        .person
        .ask("kbp", HIDE_KNOWLEDGE, &["visibility", &known]);
    stage.change(ask.input(json!({"ai": deny(), "reason": "架空の訳"})))?;

    let (mut blocked, mut chosen, mut heard) = (Vec::new(), Vec::new(), Vec::new());
    let mut seen: Option<Call> = None;
    for (name, talk, _) in talks {
        let label = |what: &str| format!("{name}の{what}");
        let (_, check) = check_switch(t, &desk, &label("切替の確かめ"), talk, "codex", "")?;
        let (_, answer) = switch(t, &desk, &label("選ばずに替える"), talk, &check, "go")?;
        // 止められたら、送れるところまでで替える。
        if answer[1] != "codex" {
            switch(
                t,
                &desk,
                &label("送れるところまでで替える"),
                talk,
                &check,
                "cut",
            )?;
        }
        blocked.push(check["blocked"].clone());
        chosen.push(answer);
        let text = format!("架空の{name}の次の頼み");
        told(t, &desk, talk, &text, false)?;
        seen = Some(desk.ended(&label("次の応答が終わる"), talk)?);
        let input = latest(t, talk, &text)?;
        // Codexに届いていなければ、目印がないことを、渡していないと数えない。
        let marks: Vec<char> = "丙丁戊"
            .chars()
            .filter(|mark| {
                let mark = format!("目印{mark}");
                input.as_deref().is_some_and(|input| input.contains(&mark))
            })
            .collect();
        heard.push(json!([input.is_some(), marks]));
    }
    let call = seen.ok_or("会話がない")?;
    t.check(REOPENED[1], &call, json!(blocked), json!([[1], [1]]));
    let expected = json!([[409, "claude"], [409, "claude"]]);
    t.check(REOPENED[2], &call, json!(chosen), expected);
    let expected = json!([[true, []], [true, []]]);
    t.check(REOPENED[3], &call, json!(heard), expected);
    Ok(())
}
