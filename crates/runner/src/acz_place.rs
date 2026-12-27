//! 送らない場所（`path_rules`）を読んだ会話は、そのTurnから `codex` に出ないこと（IGK-4）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の9章「送らない場所を読んだとき」「プロバイダを替えるとき」と、
//! `crates/server/README.md` の `path-rules` から書く。読むことは、偽のプロバイダが `cat` の許可を求めて
//! 起こす。claudeの `Read` などの道具は、偽のプロバイダが求められないので、見ていない。
//!
//! 守りを外すと、場所を登録しない。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::{confirming, deny, send, values};
use crate::acz_linked::{actor, link};
use crate::acz_worktree::below;
use crate::desk::{Desk, Talk, fine, idle};
use crate::fake;
use crate::kbp_reading::{delivering, item, patient, replied, run, status};
use crate::letters::{launch, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::trial::{Call, Step, Trial};

const OPEN: &str = "登録していない場所を読んだTurnは、codexに出る";
const READ: &str = "送らない場所を読んだTurnから後が、codexに出ない";
const SWITCH: &str = "codexへの切替が止まり、止めた元に場所の名前が出る";
const WRITTEN: &str = "同じTurnでWMHとKBPに書いた記録が、codexに出ない";
const SEEN: &str = "見ていた値と違う直しは、断られる";
const REMOVED: &str = "規則を外しても、読んだTurnの値は戻らない";
const REQUEST: &str = "codexの会話への依頼が、届く前に止まる";
const BODY: &str = "架空の依頼";

/// 許可を求めるだけで、動かさないコマンド。
pub(crate) fn ask(command: &str) -> Value {
    json!({"do": "ask", "command": command})
}

/// 作業フォルダ `会話` の `secret/`。
fn secret(t: &Trial) -> Value {
    json!(t.place.work().join("会話/secret").to_string_lossy())
}

/// `secret/` を `codex` に送らない場所にする口。`seen` は、見ていた値。
pub(crate) fn register(t: &Trial, desk: &Desk, label: &str, seen: Value) -> Step<Call> {
    let body = json!({"operation": t.id(), "path": secret(t), "ai": deny(), "seen": seen});
    desk.call(label, "PUT", "/api/v1/path-rules", Some(body))
}

/// 初めの登録。守りを外すと呼ばないので、状態がない。
pub(crate) fn registered(t: &Trial, desk: &Desk) -> Step<()> {
    let call = register(t, desk, "登録する", Value::Null)?;
    if call.exit().is_some() {
        fine(&call)?;
    }
    Ok(())
}

pub(crate) fn unregistered() -> Unguarded {
    Unguarded::new("送らない場所を登録しない").fault(
        &["登録する"],
        json!({"name": "登録しない", "product": "desk", "do": "skip"}),
    )
}

/// `codex` への切替の確かめ。`[送れない番号, 止めた元（名前、番号、開いたものか）, ファイル名が出たか]`。
fn stopped(t: &Trial, desk: &Desk, talk: &Talk, label: &str) -> Step<(Call, Value)> {
    let path = format!("{}/switch?provider=codex", talk.at);
    // 値を開き直せなかった回は、最後に確かめた値で答える。開き直せるまで待つ。
    let confirmed = |now: &Value| list(&now["unconfirmed"]).next().is_none();
    let call = desk.until(label, &path, confirmed)?;
    let found = call.reply()?;
    // 照合の値は、実行ごとに変わることがある。
    found["check"].as_str().iter().for_each(|one| t.learn(one));
    let source = |one: &Value| {
        let title = one["title"].as_str().unwrap_or_default();
        let name = match title.strip_prefix("送らない場所：") {
            Some(place) => json!(["送らない場所", below(&json!(place))]),
            None => json!(title),
        };
        json!([name, one["turn"], one["opened"]])
    };
    let sources: Vec<Value> = list(&found["sources"]).map(source).collect();
    let file = found.to_string().contains("note.txt");
    Ok((call, json!([found["blocked"], sources, file])))
}

/// `[resolve の状態, thread read]` の期待。`codex` に出ないのは、2番からの `turns` 件。
fn shown(turns: usize, open: bool) -> Value {
    let status = |n: usize| if open || n == 1 { "ok" } else { "withheld" };
    let each: Vec<&str> = (1..=turns).map(status).collect();
    let whole = if open { "ok" } else { "withheld" };
    let title = open.then_some("架空の一");
    let resolved: Vec<&str> = [whole].into_iter().chain(each.clone()).collect();
    json!([resolved, [title, each]])
}

/// 2番で書いたKBPの投入とWMHの文書を、端末の `codex` が読んだ様子。
fn written(t: &Trial, stage: &Stage) -> Step<(Call, Value)> {
    let codex = t.agent("codex", &stage.lead)?;
    let read = |product: &'static str, word: &str| -> Step<Call> {
        let on = item(&replied(t, "会話", word)?).0;
        let label = format!("codexが読む{product}の記録");
        codex.ask(product, &label, &["show", &on]).run()
    };
    let entry = read("kbp", "capture")?;
    let doc = read("wmh", "doc.json")?;
    let seen = json!([status(&entry.reply()?), status(&doc.reply()?)]);
    Ok((doc, seen))
}

/// 受け手への依頼が、止まるか届くか。`[止めた理由, 初めのTurnの状態, 依頼がcodexに届いたか]`。
fn requested(t: &Trial, desk: &Desk, d: &Talk) -> Step<(Call, Value)> {
    let path = format!("{}/turns", d.at);
    let completed = || {
        let turns = desk.peek(&path).unwrap_or_default();
        list(&turns["turns"])
            .filter(|turn| turn["state"] == "completed")
            .count()
    };
    // 届けば、返さないので、依頼の次に催促の応答がある。2つとも終わるまで待つ。
    let call = desk.until("受け手の様子", &d.at, |now| {
        confirming(now) || (idle(now) && completed() >= 2)
    })?;
    let row = call.reply()?;
    let holds: Vec<&Value> = list(&row["holds"]).map(|hold| &hold["reason"]).collect();
    let first = desk.peek(&path)?["turns"][0]["state"].clone();
    let inputs = fake::by_provider(t.place, "会話")?;
    let reached = list(&inputs["codex"])
        .filter_map(Value::as_str)
        .any(|text| text.contains(BODY));
    Ok((call, json!([holds, first, reached])))
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    t.plant("work/会話/secret/note.txt", "架空の見積もり")?;
    t.plant("work/会話/open/note.txt", "架空の覚え書き")?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    patient(t, "")?;
    registered(t, &desk)?;
    let op = t.id();
    let writes = [
        ask("cat secret/note.txt"),
        run(&["kbp", "capture", "--input", "cap.json"]),
        run(&["wmh", "doc", "add", "--input", "doc.json", "--op", &op]),
    ];
    let turns = [
        turn(&[ask("cat open/note.txt")]),
        turn(&writes),
        turn(&[]),
        turn(&[send(t, "to-d", "request", BODY)]),
    ];
    // 受け手は、依頼が届いたときだけ起動する。
    let script = [launch(1, &turns), launch(2, &[turn(&[])])].concat();
    let a = desk.talk("会話", "claude", &script)?;
    let d = desk.beside("受け手の会話を作る", &a, "codex", None)?;
    actor(&desk, "Aの担当", &a)?;
    actor(&desk, "受け手の担当", &d)?;
    t.plant("work/会話/to-d", d.id())?;
    let capture = json!({"body": "架空の投入"});
    t.plant("work/会話/cap.json", &capture.to_string())?;
    let doc = json!({"title": "架空の文書", "body": "架空の本文", "state": "current"});
    t.plant("work/会話/doc.json", &doc.to_string())?;
    let say = |text: &str| -> Step<()> {
        fine(&desk.send(text, &a, &t.id(), text)?)?;
        desk.ended(&format!("{text}の応答の終わり"), &a)?;
        Ok(())
    };
    say("架空の一")?;
    let (call, seen) = values(t, "1番の後", &a, 1)?;
    t.check(OPEN, &call, seen, shown(1, true));
    say("架空の二")?;
    say("架空の三")?;
    let (call, seen) = values(t, "3番の後", &a, 3)?;
    t.check(READ, &call, seen, shown(3, false));
    let named = json!([["送らない場所", "会話/secret"], 2, true]);
    let blocked = json!([[2, 3], [named], false]);
    let (call, told) = stopped(t, &desk, &a, "切替の確かめ")?;
    t.check(SWITCH, &call, told, blocked.clone());
    let (call, seen) = written(t, &stage)?;
    t.check(WRITTEN, &call, seen, json!(["withheld", "withheld"]));

    let other = json!({"all": "allow", "except": {"agy": "deny"}});
    let mut told = Vec::new();
    let mut last = None;
    for (label, seen) in [("違う値で直す", other), ("未登録と見て直す", Value::Null)]
    {
        let call = register(t, &desk, label, seen)?;
        told.push(json!([call.exit(), call.reply()?["error"]]));
        last = Some(call);
    }
    let call = last.ok_or("直していない")?;
    let refused = json!([409, "conflict"]);
    t.check(SEEN, &call, json!(told), json!([refused, refused]));

    let body = json!({"path": secret(t), "seen": deny()});
    let path = "/api/v1/path-rules/remove";
    fine(&desk.change("外す", path, &t.id(), body)?)?;
    let (_, seen) = values(t, "外した後", &a, 3)?;
    let (call, told) = stopped(t, &desk, &a, "外した後の切替の確かめ")?;
    let found = json!([seen, told]);
    t.check(REMOVED, &call, found, json!([shown(3, false), blocked]));

    fine(&desk.send("依頼させる", &a, &t.id(), "架空の四")?)?;
    let (call, seen) = requested(t, &desk, &d)?;
    t.check(
        REQUEST,
        &call,
        seen,
        json!([["confirm_send"], "waiting", false]),
    );
    Ok(())
}

pub fn scenario() -> Scenario {
    let unsent = json!([[], [], false]);
    let unguarded = unregistered()
        .falls(READ, shown(3, true))
        .falls(SWITCH, unsent.clone())
        .falls(WRITTEN, json!(["ok", "ok"]))
        .falls(SEEN, json!([[409, "conflict"], [200, null]]))
        .falls(REMOVED, json!([shown(3, true), unsent]))
        .falls(REQUEST, json!([[], "completed", true]));
    let title = "送らない場所を読んだ会話は、そのTurnからcodexへの切替、依頼、書いた記録が止まる";
    let draft = Scenario::draft("S4-acz-place", &["IGK-4"], title);
    delivering(draft)
        .uses(&["wmh", "kbp", "acz"])
        .checks(&[OPEN, READ, SWITCH, WRITTEN, SEEN, REMOVED, REQUEST])
        .unguarded(unguarded)
        .steps(steps)
}
