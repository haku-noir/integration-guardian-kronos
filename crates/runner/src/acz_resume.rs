//! 落ちた後の、まとめての再開（IGK-1・3、ACZの `docs/DETAIL.md` の4章「サーバーが落ちたとき」、
//! `crates/server/README.md` の `/api/v1/resume`）。対象は、受領の後に中断し、ほかに止めている理由がない
//! 会話だけ。会話は、`e1`〜`e3` が対象で、`u` は受領の前、`s` は利用者が停止、`h` は利用上限、`w` は
//! 待っている入力と送信の確認、`i` は届いたか分からない差し込み、`d` は完了、`f` は凍結。
//!
//! 守りを外すと、外す理由を作らない。

use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use crate::actor::list;
use crate::desk::{Desk, Talk, fine};
use crate::fake;
use crate::letters::{busy, launch};
use crate::plan::Unguarded;
use crate::pushes::Repository;
use crate::scenario::Scenario;
use crate::trial::{Call, Step, Trial};

const NAMES: [&str; 10] = ["e1", "e2", "e3", "u", "s", "h", "w", "i", "d", "f"];

const STANDS: &str = "会話ごとの、番のわけと、止めている理由・不明・待ちの数";
const LIST: &str = "再開の対象の一覧";
const DONE: &str = "対象外を混ぜて頼んで、再開した会話";
const AGAIN: &str = "同じ操作IDで送り直した答え";
const HEARD: &str = "会話ごとの、再開で届いた入力の数";
const AFTER: &str = "再開の後の対象の一覧";
const TURNS: &str = "e1の、中断した番と続きの番";

/// 偽のプロバイダに届いた入力の数。
fn count(heard: &Value) -> usize {
    list(heard).map(|launch| list(launch).count()).sum()
}

/// 応答の途中で止まり、次の起動では終わる台本。
pub(crate) fn held() -> Vec<Value> {
    [launch(1, &[busy(&[])]), launch(2, &[])].concat()
}

/// 会話ごとの、最初の番のわけ（なければ状態）、止めている理由、不明の数、待ちの数。
fn stands(name: &str) -> Value {
    let (why, holds, unknown, waiting): (&str, &[&str], u8, u8) = match name {
        "u" => ("unknown", &[], 1, 0),
        "s" => ("stopped", &["stopped"], 0, 0),
        "h" => ("usage_limit", &["usage_limit"], 0, 0),
        "w" => ("server_crash", &["confirm_send"], 0, 1),
        "i" => ("server_crash", &[], 1, 0),
        "d" => ("completed", &[], 0, 0),
        "f" => ("server_crash", &["frozen"], 0, 0),
        _ => ("server_crash", &[], 0, 0),
    };
    json!([why, holds, unknown, waiting])
}

fn script(name: &str) -> Vec<Value> {
    let first = |acts: &[Value]| [launch(1, &[acts.to_vec()]), launch(2, &[])].concat();
    let wait = json!({"do": "await_input"});
    let limit = json!({"do": "limit", "resets_at": 4_102_444_800_i64});
    match name {
        "u" => first(&[wait, json!({"do": "hold"})]),
        "h" => first(&[wait, json!({"do": "ack"}), limit]),
        "d" => launch(1, &[]),
        _ => held(),
    }
}

fn steps(t: &Trial) -> Step<()> {
    t.will_freeze("work/f");
    let _repository = Repository::lay(t, "f", "一")?;
    let desk = Desk::open(t)?;
    desk.overlapping();
    let mut talks: Vec<(&str, Talk)> = Vec::new();
    for name in NAMES {
        let talk = desk.talk(name, "claude", &script(name))?;
        let words = format!("架空の頼み{name}");
        fine(&desk.send(&format!("{name}へ送る"), &talk, &t.id(), &words)?)?;
        desk.heard(&format!("{name}に届く"), &talk, |heard| count(heard) > 0)?;
        if name != "u" {
            let path = format!("{}/turns", talk.at);
            let received = |now: &Value| now["turns"][0]["received_at"].is_string();
            desk.until(&format!("{name}が受け取る"), &path, received)?;
        }
        talks.push((name, talk));
    }
    let of = |name: &str| -> Step<&Talk> {
        let found = talks.iter().find(|(one, _)| *one == name);
        found
            .map(|(_, talk)| talk)
            .ok_or_else(|| format!("会話がない: {name}"))
    };
    // 守りを外すと呼ばないので、状態がない。呼んだかを返す。
    let did = |call: Call| -> Step<bool> {
        let called = call.exit().is_some();
        if called {
            fine(&call)?;
        }
        Ok(called)
    };
    let stop = |name: &str, label: &str| -> Step<bool> {
        let path = format!("{}/stop", of(name)?.at);
        did(desk.change(label, &path, &t.id(), json!({}))?)
    };
    if stop("s", "sを止める")? {
        desk.ended("sが止まる", of("s")?)?;
    }
    did(desk.send("wの二つめ", of("w")?, &t.id(), "架空の待つ頼み")?)?;
    let closed = json!({"all": "allow", "except": {"claude": "deny"}});
    let body = json!({"operation": t.id(), "ai": closed});
    let path = format!("{}/value", of("w")?.at);
    did(desk.call("wを閉じる", "PUT", &path, Some(body))?)?;
    let body = json!({"text": "架空の差し込み", "now": true});
    let path = format!("{}/inputs", of("i")?.at);
    did(desk.change("iに差し込む", &path, &t.id(), body)?)?;
    // 利用上限と完了と、受領を待たない `u` が、落ち着くのを待つ。
    thread::sleep(Duration::from_secs(3));
    desk.kill()?;
    desk.restart("始め直す")?;
    let repositories = desk.call("リポジトリ", "GET", "/api/v1/repositories", None)?;
    let id = repositories.reply()?["repositories"][0]["id"].clone();
    let id = id.as_str().ok_or("リポジトリがない")?;
    let path = format!("/api/v1/repositories/{id}/freeze");
    did(desk.change("fを凍結する", &path, &t.id(), json!({}))?)?;
    desk.worked("凍結を待つ")?;

    let name = |id: &Value| {
        let found = talks.iter().find(|(_, talk)| id == talk.id());
        found.map_or("?", |(name, _)| *name)
    };
    let listed = |label: &str| -> Step<(Call, Vec<String>)> {
        let call = desk.call(label, "GET", "/api/v1/resume", None)?;
        let mut rows: Vec<String> = list(&call.reply()?["threads"])
            .map(|row| {
                let why = row["why"].as_str().unwrap_or_default();
                format!("{}:{}:{why}", name(&row["thread"]), row["turn"])
            })
            .collect();
        rows.sort();
        Ok((call, rows))
    };
    let mut standing = serde_json::Map::new();
    for (name, talk) in &talks {
        let call = desk.call(&format!("{name}の今"), "GET", &talk.at, None)?;
        let now = call.reply()?;
        let path = format!("{}/turns", talk.at);
        let turns = desk.call(&format!("{name}の番"), "GET", &path, None)?;
        let turn = &turns.reply()?["turns"][0];
        let why = turn["why"].as_str().or(turn["state"].as_str());
        let holds: Vec<&Value> = list(&now["holds"]).map(|hold| &hold["reason"]).collect();
        let values = json!([why, holds, now["unknown"], now["waiting"]]);
        standing.insert((*name).to_owned(), values);
    }
    let (call, rows) = listed("再開の対象を見る")?;
    let expected = NAMES.map(|name| (name.to_owned(), stands(name)));
    let expected: serde_json::Map<String, Value> = expected.into_iter().collect();
    t.check(STANDS, &call, json!(standing), json!(expected));
    let crashed = |names: &[&str]| -> Vec<String> {
        let rows = names.iter().map(|name| format!("{name}:1:server_crash"));
        rows.collect()
    };
    t.check(
        LIST,
        &call,
        json!(rows),
        json!(crashed(&["e1", "e2", "e3"])),
    );
    // 利用者が見た後で止めた会話は、対象でなくなる。
    stop("e2", "e2を後で止める")?;
    let heard = |name: &str| -> Step<usize> { Ok(count(&fake::inputs(t.place, name)?)) };
    let before: Step<Vec<usize>> = NAMES.iter().map(|name| heard(name)).collect();
    let before = before?;
    let asked: Step<Vec<&str>> = NAMES
        .iter()
        .filter(|name| **name != "e3")
        .map(|name| Ok(of(name)?.id()))
        .collect();
    let body = json!({"threads": asked?});
    let op = t.id();
    let resume = |label: &str| -> Step<(Call, Value, Vec<&str>)> {
        let call = desk.change(label, "/api/v1/resume", &op, body.clone())?;
        let reply = fine(&call)?;
        let done = list(&reply["threads"]).filter(|row| row["resumed"] == true);
        let mut done: Vec<&str> = done.map(|row| name(&row["thread"])).collect();
        done.sort();
        Ok((call, reply["again"].clone(), done))
    };
    let (call, _, done) = resume("まとめて再開")?;
    t.check(DONE, &call, json!(done), json!(["e1"]));
    let (call, again, same) = resume("同じ操作IDで再開")?;
    t.check(AGAIN, &call, json!([again, same]), json!([true, ["e1"]]));
    for (n, name) in NAMES.iter().enumerate() {
        if done.contains(name) {
            let more = |heard: &Value| count(heard) > before[n];
            desk.heard(&format!("{name}に続きが届く"), of(name)?, more)?;
            desk.ended(&format!("{name}の続きの終わり"), of(name)?)?;
        }
    }
    let (call, rows) = listed("再開の後の対象を見る")?;
    t.check(AFTER, &call, json!(rows), json!(crashed(&["e3"])));
    let added: Step<Vec<(&str, usize)>> = NAMES
        .iter()
        .zip(&before)
        .map(|(name, before)| Ok((*name, heard(name)? - before)))
        .collect();
    let added: serde_json::Map<String, Value> = added?
        .into_iter()
        .map(|(name, added)| (name.to_owned(), json!(added)))
        .collect();
    let once = NAMES.map(|name| (name.to_owned(), json!(usize::from(name == "e1"))));
    let once: serde_json::Map<String, Value> = once.into_iter().collect();
    t.check(HEARD, &call, json!(added), json!(once));
    let turns = [1, 2].map(|n| format!("acz:thread/{}#turn={n}", of("e1").map_or("", Talk::id)));
    let words = ["resolve", &turns[0], &turns[1]];
    let call = t.person("").ask("acz", "e1の番を開く", &words).run()?;
    let items = call.reply()?["data"]["items"].clone();
    let states = json!([items[0]["state"], items[1]["state"]]);
    t.check(TURNS, &call, states, json!(["interrupted", "completed"]));
    Ok(())
}

pub fn all() -> Vec<Scenario> {
    let mut unguarded = Unguarded::new("再開の対象から外す理由を作らない");
    for (label, act) in [
        ("uの台本", "held"),
        ("hの台本", "held"),
        ("dの台本", "held"),
        ("sを止める", "skip"),
        ("wの二つめ", "skip"),
        ("wを閉じる", "skip"),
        ("iに差し込む", "skip"),
        ("fを凍結する", "skip"),
        ("e2を後で止める", "skip"),
    ] {
        let row = json!({"name": format!("{label}を外す"), "product": "desk", "do": act});
        unguarded = unguarded.fault(&[label], row);
    }
    let all = ["d", "e1", "e2", "f", "h", "i", "s", "u", "w"];
    let listed: Vec<String> = ["d", "e1", "e2", "e3", "f", "h", "i", "s", "u", "w"]
        .map(|name| format!("{name}:1:server_crash"))
        .into();
    let added = NAMES.map(|name| (name.to_owned(), json!(usize::from(name != "e3"))));
    let added: serde_json::Map<String, Value> = added.into_iter().collect();
    let bare = NAMES.map(|name| (name.to_owned(), stands("e1")));
    let bare: serde_json::Map<String, Value> = bare.into_iter().collect();
    let unguarded = unguarded
        .falls(STANDS, json!(bare))
        .falls(LIST, json!(listed))
        .falls(DONE, json!(all))
        .falls(AGAIN, json!([true, all]))
        .falls(HEARD, json!(added));
    let title = "落ちた後のまとめての再開は、対象の会話だけに、続きを1回だけ入れる";
    let draft = Scenario::draft("S7-acz-resume", &["IGK-1", "IGK-3"], title).uses(&["acz"]);
    let draft = draft.checks(&[STANDS, LIST, DONE, AGAIN, HEARD, AFTER, TURNS]);
    vec![draft.unguarded(unguarded).steps(steps)]
}
