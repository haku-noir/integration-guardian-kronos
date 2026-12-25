//! 10の会話に、同時に入力を送るシナリオ（S10）。3つのプロバイダを混ぜる。
//!
//! 応答は、10の会話が全部進んでいる間、合図を待たせる。だから、混み合いは毎回同じになる。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz::{made, turns};
use crate::desk::{Desk, Sending, Talk, fine};
use crate::fake::FAKES;
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::trial::{Call, Step};

const TALKS: usize = 10;
/// 守りを外す会話。
const ONE: usize = 3;
const CHECKS: [&str; 5] = [
    "受けた答え",
    "送り直しの答え",
    "届いた入力",
    "返事",
    "Turnの一覧",
];

fn asked(n: usize) -> String {
    format!("架空の頼み{n}")
}

/// `turn` 回目の応答の文。会話ごとに違うので、混ざれば分かる。
fn answer(n: usize, turn: usize) -> String {
    format!("架空の返事{n}、{turn}回目")
}

/// 会話の記録にある、エージェントの発言。
fn said(desk: &Desk, label: &str, talk: &Talk) -> Step<Value> {
    let events = desk.call(label, "GET", &format!("{}/events", talk.at), None)?;
    let events = fine(&events)?;
    if events["more"] != false {
        return Err("会話の記録に、続きがある".into());
    }
    let agent = list(&events["events"]).filter(|event| event["kind"] == "agent");
    Ok(agent.map(|event| event["text"].clone()).collect())
}

/// それぞれ一度だけ届き、返事が、別の会話に入らない（ACZ-1、2、4、56）。
pub(crate) fn crowded() -> Scenario {
    let title = "10の会話に同時に入力を送り、応答の途中で、全部を同時に送り直す";
    // 会話ごとの値。`twice` の会話だけは、送り直しで2つめの応答ができた形。
    let all = |twice: Option<usize>, row: fn(usize, usize) -> Value| -> Value {
        let times = |n| if Some(n) == twice { 2 } else { 1 };
        let rows = |n| (1..=times(n)).map(|turn| row(n, turn)).collect::<Value>();
        (0..TALKS).map(rows).collect()
    };
    let heard = move |twice| all(twice, |n, _| json!(asked(n)));
    let replies = move |twice| all(twice, |n, turn| json!(answer(n, turn)));
    let ended = move |twice| {
        all(twice, |n, turn| {
            json!([turn, "completed", null, [asked(n)]])
        })
    };
    let same = |new: Option<usize>| -> Value {
        let row = |n| {
            if Some(n) == new {
                json!([false, false])
            } else {
                json!([true, true])
            }
        };
        (0..TALKS).map(row).collect()
    };
    let unguarded = Unguarded::new("1つの会話だけ、送り直しの操作IDを新しくする")
        .fault(
            &["会話3へ送り直す"],
            json!({"name": "操作IDを作り直す", "product": "desk", "do": "new_op"}),
        )
        .falls(CHECKS[1], same(Some(ONE)))
        .falls(CHECKS[2], heard(Some(ONE)))
        .falls(CHECKS[3], replies(Some(ONE)))
        .falls(CHECKS[4], ended(Some(ONE)));
    Scenario::draft("S10-acz", &["IGK-3"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(move |t| {
            let desk = Desk::open(t)?;
            let mut talks = Vec::new();
            for n in 0..TALKS {
                let provider = FAKES[n % FAKES.len()].0;
                let round = |turn| {
                    let mut lines = vec![json!({"do": "await_input"})];
                    // agyには、受領の知らせがない。
                    if provider != "agy" {
                        lines.push(json!({"do": "ack"}));
                    }
                    if turn == 1 {
                        lines.push(json!({"do": "wait", "file": "go"}));
                    }
                    let say = json!({"do": "say", "text": answer(n, turn)});
                    lines.extend([say, json!({"do": "complete"})]);
                    lines
                };
                let script = [round(1), round(2)].concat();
                talks.push(desk.talk(&format!("会話{n}"), provider, &script)?);
            }
            let ops: Vec<String> = talks.iter().map(|_| t.id()).collect();
            let texts: Vec<String> = (0..TALKS).map(asked).collect();
            let send = |what: &str| -> Step<Vec<Call>> {
                let one = |n: usize| -> Sending {
                    (format!("会話{n}へ{what}"), &talks[n], &*ops[n], &*texts[n])
                };
                desk.together(&(0..TALKS).map(one).collect::<Vec<_>>())
            };
            let first = send("送る")?;
            let last = &first[TALKS - 1];
            let refs: Step<Vec<Value>> = first
                .iter()
                .map(|one| Ok(made(&fine(one)?).clone()))
                .collect();
            let refs = refs?;
            let of = |(one, talk): (&Value, &Talk)| {
                let id = talk.at.rsplit('/').next().unwrap_or_default();
                one.as_str() == Some(&*format!("acz:thread/{id}#turn=1"))
            };
            let taken: Value = refs.iter().zip(&talks).map(of).collect();
            t.check(CHECKS[0], last, taken, vec![true; TALKS]);
            // 全部が合図を待つので、この後は、10の応答が同時に進んでいる。
            for (n, talk) in talks.iter().enumerate() {
                desk.until(&format!("会話{n}が応答している"), &talk.at, |now| {
                    // 裏の処理の数は、初めは「分からない」で、少し後に決まる。
                    now["link"]["now"] == "answering" && now["link"]["running"] == 0
                })?;
                desk.heard(&format!("会話{n}に届く"), talk, |heard| {
                    list(heard).flat_map(list).next().is_some()
                })?;
            }
            let mut again = Vec::new();
            let resent = send("送り直す")?;
            for (one, first) in resent.iter().zip(&refs) {
                let reply = fine(one)?;
                again.push(json!([reply["again"], made(&reply) == first]));
            }
            t.check(CHECKS[1], &resent[TALKS - 1], again, same(None));
            for talk in &talks {
                t.put(&talk.folder, "go")?;
            }
            let (mut inputs, mut words, mut rows) = (Vec::new(), Vec::new(), Vec::new());
            let mut read = None;
            for (n, talk) in talks.iter().enumerate() {
                desk.ended(&format!("会話{n}の終わり"), talk)?;
                let got = desk.heard(&format!("会話{n}に届いた全部"), talk, |_| true)?;
                // Codexは、会話を開く前にも一度起動するので、起動では分けない。
                inputs.push(
                    list(&got.reply()?)
                        .flat_map(list)
                        .cloned()
                        .collect::<Value>(),
                );
                words.push(said(&desk, &format!("会話{n}の記録"), talk)?);
                let (call, turns) = turns(&desk, &format!("会話{n}のTurn"), talk)?;
                rows.push(turns);
                read = Some(call);
            }
            let read = read.ok_or("会話がない")?;
            t.check(CHECKS[2], &read, inputs, heard(None));
            t.check(CHECKS[3], &read, words, replies(None));
            t.check(CHECKS[4], &read, rows, ended(None));
            Ok(())
        })
}
