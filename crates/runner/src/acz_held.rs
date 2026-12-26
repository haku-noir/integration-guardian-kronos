//! 会話を、あるプロバイダに送れなくして、止まることと、届いた先を見る部品。
//!
//! 操作は、ACZの `crates/server/README.md` の口。守りを外す失敗（`other_reader`、`loosen`、`stay`）は、
//! 値と切替の呼び出しに起こす。

use std::path::Path;

use serde_json::{Map, Value, json};

use crate::actor::list;
use crate::desk::{Desk, Talk, fine, idle};
use crate::letters::{acz, parts};
use crate::trial::{Call, Step, Trial};

/// `codex` だけに送れない値。
pub fn deny() -> Value {
    json!({"all": "allow", "except": {"codex": "deny"}})
}

/// 利用者が、会話の値を決める。返すのは、操作ID。
pub fn value(t: &Trial, desk: &Desk, label: &str, talk: &Talk, ai: Value) -> Step<String> {
    let op = t.id();
    let body = json!({"operation": op, "ai": ai});
    let path = format!("{}/value", talk.at);
    fine(&desk.call(label, "PUT", &path, Some(body))?)?;
    Ok(op)
}

/// 送ってよいかの確認待ちで止まっているか。
pub fn confirming(now: &Value) -> bool {
    list(&now["holds"]).any(|hold| hold["reason"] == "confirm_send")
}

/// 送ってよいかの確認待ちで止まるか、待ちがなくなるまで待つ。返すのは、止めた理由。止まっていなければ
/// `null`。
pub fn settle(desk: &Desk, label: &str, talk: &Talk) -> Step<(Call, Value)> {
    let call = desk.until(label, &talk.at, |now| confirming(now) || idle(now))?;
    let reason = call.reply()?["holds"][0]["reason"].clone();
    Ok((call, reason))
}

/// `kind` の入力が `count` 件そろうまで待つ。`done` なら、終わった応答のものだけを数える。
pub fn arrived(
    desk: &Desk,
    label: &str,
    talk: &Talk,
    (kind, count): (&str, usize),
    done: bool,
) -> Step<()> {
    let path = format!("{}/turns", talk.at);
    let ready = |now: &Value| {
        let turns = list(&now["turns"]).filter(|turn| !done || turn["state"] == "completed");
        let inputs = turns.flat_map(|turn| list(&turn["inputs"]));
        inputs.filter(|input| input["kind"] == kind).count() >= count
    };
    desk.until(label, &path, ready).map(drop)
}

/// 初めの待ちの入力を、届けないと決める。確認待ちで止まっている会話に使う。
pub fn withhold(t: &Trial, desk: &Desk, label: &str, talk: &Talk) -> Step<()> {
    let path = format!("{}/turns", talk.at);
    let read = fine(&desk.call(&format!("{label}：待ちを読む"), "GET", &path, None)?)?;
    let waiting = list(&read["turns"]).find(|turn| turn["state"] == "waiting");
    let input = waiting.and_then(|turn| turn["inputs"][0]["id"].as_str());
    let input = input.ok_or_else(|| format!("待ちの入力がない: {read}"))?;
    let path = format!("{}/inputs/{input}/withhold", talk.at);
    fine(&desk.change(label, &path, &t.id(), json!({}))?)?;
    Ok(())
}

/// 引数に `body` があるコマンドが終わるまで待ち、その答えを返す。
///
/// 続けて動くコマンドがあるときは、最後のものを指す。途中で読むと、記録が毎回変わる。
pub fn ran_with(desk: &Desk, label: &str, talk: &Talk, body: &str) -> Step<Value> {
    let with = |row: &&Value| list(&row["argv"]).any(|arg| arg == body);
    let call = desk.ran(label, talk, |done| list(done).any(|row| with(&row)))?;
    let done = call.reply()?;
    let found = list(&done).find(with).map(|row| row["reply"].clone());
    found.ok_or_else(|| format!("コマンドがない: {body}"))
}

/// 送信の答えにある、依頼か連絡の番号。
pub fn message(reply: &Value) -> Step<String> {
    let made = reply["data"]["items"][0]["ref"].as_str();
    let id = made.and_then(|made| made.rsplit_once('/'));
    let id = id.ok_or_else(|| format!("依頼の番号がない: {reply}"))?;
    Ok(id.1.to_owned())
}

/// 切替の確かめ。`allow` は、利用者が見て許すTurnの番号（`,` で区切る）。
pub fn check_switch(
    t: &Trial,
    desk: &Desk,
    label: &str,
    talk: &Talk,
    to: &str,
    allow: &str,
) -> Step<(Call, Value)> {
    let path = format!("{}/switch?provider={to}&allow={allow}", talk.at);
    let call = desk.call(label, "GET", &path, None)?;
    let seen = fine(&call)?;
    // 照合の値は、実行ごとに変わることがある。
    seen["check"].as_str().iter().for_each(|one| t.learn(one));
    Ok((call, seen))
}

/// 確かめた結果を渡して、選ぶ。返すのは、`[答えの状態, 会話の今のプロバイダ]`。断られても返す。
pub fn switch(
    t: &Trial,
    desk: &Desk,
    label: &str,
    talk: &Talk,
    seen: &Value,
    answer: &str,
) -> Step<(Call, Value)> {
    let body = json!({"operation": t.id(), "provider": seen["to"], "check": seen["check"],
                      "answer": answer, "allow": seen["allow"]});
    let path = format!("{}/switch", talk.at);
    let told = desk.call(label, "POST", &path, Some(body))?;
    let now = desk.call(&format!("{label}：後の会話"), "GET", &talk.at, None)?;
    let found = json!([told.exit(), fine(&now)?["provider"]]);
    Ok((now, found))
}

/// 外から、`reader`（`ai:codex` など）を読む相手にして、`acz` の読む操作を呼ぶ。
pub fn read(t: &Trial, reader: &str, label: &str, words: &[&str]) -> Step<Call> {
    let asked = t.person("").ask("acz", label, words);
    asked.env("ACZ_FOR", Path::new(reader)).run()
}

/// `codex` から見た、会話の値。`[resolve の状態, thread read]`。resolve は、会話、1番、2番…の順。
/// thread read は `[題, 番ごとの状態]` か、断った記号。
pub fn values(t: &Trial, label: &str, talk: &Talk, turns: usize) -> Step<(Call, Value)> {
    let whole = format!("acz:thread/{}", talk.id());
    let turn = |n: usize| format!("{whole}#turn={n}");
    let refs: Vec<String> = [whole.clone()]
        .into_iter()
        .chain((1..=turns).map(turn))
        .collect();
    let words: Vec<&str> = ["resolve"]
        .into_iter()
        .chain(refs.iter().map(String::as_str))
        .collect();
    let resolved = read(t, "ai:codex", &format!("{label}（resolve）"), &words)?.reply()?;
    let statuses: Value = list(&resolved["data"]["items"])
        .map(|item| item["status"].clone())
        .collect();
    let what = format!("{label}（thread read）");
    let call = read(t, "ai:codex", &what, &["thread", "read", &whole])?;
    let reply = call.reply()?;
    let shown = match reply["data"]["turns"].as_array() {
        Some(turns) => {
            let each: Value = turns.iter().map(|turn| turn["status"].clone()).collect();
            json!([reply["data"]["title"], each])
        }
        None => reply["error"]["code"].clone(),
    };
    Ok((call, json!([statuses, shown])))
}

/// 目印の字ごとの、受け取ったプロバイダ。`found` は [`Desk::marks`] の返事。
pub fn reached(found: &Value, wanted: &str) -> Value {
    let received = found["received"].as_object();
    let of = |mark: String| -> Value {
        let has = |marks: &Value| list(marks).any(|one| *one == mark);
        let providers = received.into_iter().flatten();
        providers
            .filter(|(_, marks)| has(marks))
            .map(|(name, _)| name.clone())
            .collect()
    };
    let marks = wanted.chars().map(String::from);
    let found: Map<String, Value> = marks.map(|mark| (mark.clone(), of(mark))).collect();
    Value::Object(found)
}

/// エージェントの送信。`to` は、相手の番号を書いたファイルの名前。
pub fn send(t: &Trial, to: &str, kind: &str, body: &str) -> Value {
    let (to, op) = (format!("<{to}"), t.id());
    acz(&[
        "send", "--to", &to, "--kind", kind, "--body", body, "--op", &op,
    ])
}

pub fn reply(t: &Trial, msg: &str, body: &str) -> Value {
    let (msg, op) = (format!("<{msg}"), t.id());
    acz(&["reply", &msg, "--as", "result", "--body", body, "--op", &op])
}

/// 引数に `words` がこの順に続くコマンドの、`count` 回目の答え。
pub fn nth_reply(
    desk: &Desk,
    label: &str,
    talk: &Talk,
    words: [&str; 2],
    count: usize,
) -> Step<Value> {
    let same = |row: &&Value| {
        let argv: Vec<&Value> = list(&row["argv"]).collect();
        argv.windows(2)
            .any(|two| *two[0] == words[0] && *two[1] == words[1])
    };
    let done = desk.ran(label, talk, |done| list(done).filter(same).count() >= count)?;
    let row = list(&done.reply()?).filter(same).nth(count - 1).cloned();
    let row = row.ok_or_else(|| format!("コマンドがない: {words:?}"))?;
    Ok(row["reply"].clone())
}

/// Fが読んだ、`count` 回目のBの様子と、`codex` から見たBの時刻。
pub fn seen_line(t: &Trial, desk: &Desk, f: &Talk, b: &Talk, count: usize) -> Step<(Value, Value)> {
    let label = format!("{count}回目の様子");
    let status = nth_reply(desk, &label, f, ["thread", "status"], count)?;
    let row = status["data"]["items"][0].clone();
    let whole = format!("acz:thread/{}", b.id());
    let label = format!("{count}回目のBの時刻");
    let resolved = read(t, "ai:codex", &label, &["resolve", &whole])?.reply()?;
    Ok((row, resolved["data"]["items"][0]["updated_at"].clone()))
}

/// 番号 `name` の、`[囲み, 本文のない知らせ]` の数。
pub fn told(texts: &Value, names: &[(String, &str)], name: &str) -> Value {
    let found = parts(texts, names);
    let count = |size: usize| {
        let same = |part: &&Value| part[1] == name && list(part).count() == size;
        list(&found).filter(same).count()
    };
    json!([count(4), count(2)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_received_each_mark_is_listed() {
        let found = json!({"received": {"claude": ["甲", "乙"], "codex": ["甲"]},
                           "read": {"codex": ["丙"]}});
        let expected = json!({"甲": ["claude", "codex"], "乙": ["claude"], "丙": []});
        assert_eq!(reached(&found, "甲乙丙"), expected);
    }
}
