//! 依頼、返信、取り下げの途中で、ACZのサーバーが落ちるシナリオ（S7）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の4章（T10、止めている理由、「途中で終わったことは添える」）と5章
//! （M2、M5、M6、430と438の決まり）から書く。組は4つあり、作業場所を分けて、1回の強制終了で見る。

use serde_json::{Value, json};

use crate::actor::list;
use crate::desk::{Desk, Talk, fine};
use crate::letters::{acz, busy, launch, listed, parts, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::trial::{Call, Step, Trial};

const ASK: &str = "架空の頼み";
const NEXT: &str = "架空の続き";

/// 組。作業場所の名前で、強制終了の時に何が途中かを分ける。
const PAIRS: [&str; 4] = ["依頼", "答え", "結果", "取り下げ"];

const CHECKS: [&str; 10] = [
    "依頼の組：受け手に届いた文",
    "依頼の組：送り手に届いた文",
    "答えの組：受け手に届いた文",
    "答えの組：送り手に届いた文",
    "結果の組：受け手に届いた文",
    "結果の組：送り手に届いた文",
    "取り下げの組：受け手に届いた文",
    "取り下げの組：送り手に届いた文",
    "同じ操作IDで送り直した答え",
    "途中で終わった応答で送ったものの一覧",
];

struct Pair {
    folder: &'static str,
    a: Talk,
    b: Talk,
    /// 依頼の番号。
    msg: String,
}

/// 台本の行。`send` は依頼、`reply` は返信、`withdraw` は取り下げ。
struct Lines<'a> {
    t: &'a Trial<'a>,
}

impl Lines<'_> {
    fn send(&self) -> Value {
        let op = self.t.id();
        acz(&[
            "send",
            "--to",
            "<to",
            "--kind",
            "request",
            "--body",
            "架空の依頼",
            "--op",
            &op,
        ])
    }

    fn reply(&self, kind: &str, body: &str) -> Value {
        let op = self.t.id();
        acz(&["reply", "<msg", "--as", kind, "--body", body, "--op", &op])
    }

    fn withdraw(&self) -> Value {
        acz(&["withdraw", "<msg", "--op", &self.t.id()])
    }

    /// 同じ操作IDで送り直す行。守りを外した流れでは、新しい操作IDにする。
    fn again(&self, line: &Value) -> Value {
        let mut again = line.clone();
        let mut argv: Vec<Value> = list(&line["argv"]).cloned().collect();
        let at = argv.iter().position(|arg| arg == "--op");
        if let Some(op) = at.and_then(|at| argv.get_mut(at + 1)) {
            *op = json!(self.t.id());
        }
        again["around"] = json!(argv);
        again
    }
}

fn wait(file: &str) -> Value {
    json!({"do": "wait", "file": file})
}

/// 組を作る。台本は、作業場所ごとに、開く順に並べる。
fn pair(desk: &Desk, t: &Trial, folder: &'static str, script: &[Vec<Value>]) -> Step<Pair> {
    let a = desk.talk(folder, "claude", &script.concat())?;
    let b = desk.beside(&format!("{folder}の受け手を作る"), &a, "codex", None)?;
    t.plant(&format!("work/{folder}/to"), b.id())?;
    let msg = String::new();
    Ok(Pair { folder, a, b, msg })
}

/// 依頼した番号。
fn made(row: &Value) -> Option<String> {
    let made = row["reply"]["data"]["items"][0]["ref"].as_str()?;
    made.rsplit_once('/').map(|(_, id)| id.to_owned())
}

/// 送り手に頼み、依頼の番号を台本に渡す。
fn begin(desk: &Desk, t: &Trial, pair: &mut Pair) -> Step<()> {
    let folder = pair.folder;
    fine(&desk.send(&format!("{folder}：送り手に頼む"), &pair.a, &t.id(), ASK)?)?;
    let done = commands(desk, pair, "依頼を出す", 1)?;
    let done = done.reply()?;
    pair.msg = made(&done[0]).ok_or_else(|| format!("依頼の番号がない: {done}"))?;
    t.plant(&format!("work/{folder}/msg"), &pair.msg)?;
    Ok(())
}

/// 組の会話が、コマンドを `n` 個動かすまで待つ。
fn commands(desk: &Desk, pair: &Pair, what: &str, n: usize) -> Step<Call> {
    let label = format!("{}：{what}", pair.folder);
    desk.ran(&label, &pair.a, |done| list(done).count() >= n)
}

/// 会話の `n` 番目のTurnが、受け取られるまで待つ。
fn received(desk: &Desk, label: &str, talk: &Talk, n: u64) -> Step<()> {
    let path = format!("{}/turns", talk.at);
    desk.until(label, &path, |now| {
        let mut turns = list(&now["turns"]);
        turns.any(|turn| turn["number"] == n && !turn["received_at"].is_null())
    })?;
    Ok(())
}

fn completed(desk: &Desk, label: &str, talk: &Talk, n: usize) -> Step<()> {
    let path = format!("{}/turns", talk.at);
    desk.until(label, &path, |now| {
        let turns = list(&now["turns"]);
        turns.filter(|turn| turn["state"] == "completed").count() >= n
    })?;
    Ok(())
}

/// 利用者が入力する。自分から次の応答が始まらない側に、送り直しの番を作る。
fn nudge(desk: &Desk, t: &Trial, pair: &Pair, talk: &Talk) -> Step<()> {
    let label = format!("{}：続きを頼む", pair.folder);
    fine(&desk.send(&label, talk, &t.id(), NEXT)?)?;
    Ok(())
}

fn stop(desk: &Desk, t: &Trial, pair: &Pair) -> Step<()> {
    let label = format!("{}：受け手を止める", pair.folder);
    let path = format!("{}/stop", pair.b.at);
    fine(&desk.change(&label, &path, &t.id(), json!({}))?)?;
    Ok(())
}

fn release(desk: &Desk, t: &Trial, pair: &Pair) -> Step<()> {
    let label = format!("{}：受け手の停止を解く", pair.folder);
    let path = format!("{}/release", pair.b.at);
    fine(&desk.change(&label, &path, &t.id(), json!({"reason": "stopped"}))?)?;
    Ok(())
}

/// 依頼の組を新しい操作IDで送り直せたなら、返事のない依頼が増える。送り手に届くまで待つ。
fn twice(desk: &Desk, pair: &Pair, done: &Value, turns: usize) -> Step<()> {
    let row = list(done).last().cloned().unwrap_or_default();
    if row["code"] == 0 && row["reply"]["data"]["again"] == false {
        completed(desk, "依頼：返信がないことが、送り手に届く", &pair.a, turns)?;
    }
    Ok(())
}

/// 全部の会話が終わるのを待ち、届いた文と、送り直しの答えを確かめる。`resent` は、組ごとの、送り直しの
/// 行を含むコマンドの数。
fn finish(
    desk: &Desk,
    t: &Trial,
    pairs: &[Pair],
    resent: [usize; 4],
    expected: &[Value; 10],
) -> Step<()> {
    let mut answers = Vec::new();
    let mut lists = Vec::new();
    for (at, (pair, n)) in pairs.iter().zip(resent).enumerate() {
        let folder = pair.folder;
        desk.ended(&format!("{folder}：送り手の応答が終わる"), &pair.a)?;
        desk.ended(&format!("{folder}：受け手の応答が終わる"), &pair.b)?;
        let done = commands(desk, pair, "動かしたコマンド", n)?;
        let rows = done.reply()?;
        let last = list(&rows).last().cloned().unwrap_or_default();
        answers.push(json!([last["code"] == 0, last["reply"]["data"]["again"]]));
        let mut names = vec![
            (pair.msg.clone(), "依頼"),
            (pair.a.id().to_owned(), "送り手"),
            (pair.b.id().to_owned(), "受け手"),
        ];
        let second = made(&last).filter(|id| *id != pair.msg);
        names.extend(second.map(|id| (id, "送り直した依頼")));
        let label = format!("{folder}：届いた文");
        let got = desk.got(&label, &pair.a, |_| true)?;
        let texts = got.reply()?;
        let received = parts(&texts["codex"], &names);
        let sent = parts(&texts["claude"], &names);
        t.check(CHECKS[at * 2], &got, received, expected[at * 2].clone());
        t.check(CHECKS[at * 2 + 1], &got, sent, expected[at * 2 + 1].clone());
        lists.push((listed(&texts["claude"], &names), got));
    }
    let (_, got) = lists.last().ok_or("組がない")?;
    t.check(CHECKS[8], got, json!(answers), expected[8].clone());
    let sent: Vec<&Value> = lists.iter().map(|(list, _)| list).collect();
    t.check(CHECKS[9], got, json!(sent), expected[9].clone());
    Ok(())
}
