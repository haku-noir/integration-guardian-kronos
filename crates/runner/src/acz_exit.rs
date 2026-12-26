//! 入力を受け取った後、受領の前に、CLIだけが終わるシナリオ（S7）。サーバーは動き続ける。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の4章（T7、T8、T11と、その下の決まり）から書く。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz::{apart, turns};
use crate::desk::{Desk, Sending, Talk, fine};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::trial::Step;

const TEXT: &str = "架空の一覧を作る";
const NEXT: &str = "架空の続きを頼む";
/// CLIが、終わる前に標準エラーに出す文と、終了コード。会話の記録に残るはずのもの。
const LAST: &str = "架空の誤りで終わります";
const CODE: u8 = 113;

const PROVIDERS: [&str; 2] = ["claude", "codex"];
/// 会話の名前。初めの2つは、受け取ったことを知らせてから終わる。後の2つは、何も出さずに終わる。
const KINDS: [&str; 4] = ["届いた", "再送", "無言", "続けて無言"];

const CHECKS: [&str; 9] = [
    "届いたか分からないと示す",
    "終わり方が、会話の記録に残る",
    "決めるまで、次を送らない",
    "届いたものとする：届いた入力",
    "届いたものとする：Turn",
    "もう一度送る：届いた入力",
    "もう一度送る：Turn",
    "何も出さずに終わる：届いた入力とTurn",
    "続けて何も出さずに終わる：届いた入力",
];

/// 会話の様子。届いたか分からないものの数、送信済みのTurn、待ちの数。
fn shown(now: &Value) -> Value {
    json!([now["unknown"], now["sent"], now["waiting"]])
}

/// 「不明」にして、利用者が決めるまで次を送らない。自分で送り直すのは、CLIが何も出さずに終わったと
/// 確かめられたときに、一度だけ。
///
/// 2回続けて何も出さずに終わったTurnは、設計の表（T7、T8）では不明、その下の説明では中断と読めるので、
/// 3回目を送らないことだけを見る。待っている入力があるときに「もう一度送る」と、どちらが先に、同じTurnで
/// 届くかは、設計に書いていないので、見ない。
pub(crate) fn exited() -> Scenario {
    let title =
        "入力を受け取った後、受領の前に、CLIだけが終わる。届いたか分からないことを、利用者が決める";
    let both = |value: Value| json!([value, value]);
    let done = |n: u8, text: &str| json!([n, "completed", null, [text]]);
    let decided = json!([1, "interrupted", "decided", [TEXT]]);
    let unguarded = Unguarded::new("何も出さずに終わらせ、届いていないと確かめられる形にする")
        .fault(
            &["claudeの届いたの台本", "codexの届いたの台本"],
            json!({"name": "何も出さない", "product": "desk", "do": "say_nothing"}),
        )
        .falls(CHECKS[0], both(json!([[0, null, 0], [1, null, 0]])))
        .falls(CHECKS[2], both(json!([[0, null, 0], [TEXT, TEXT, NEXT]])))
        .falls(CHECKS[3], both(json!([TEXT, TEXT, NEXT])))
        .falls(CHECKS[4], both(json!([done(1, TEXT), done(2, NEXT)])));
    Scenario::draft("S7-acz-exit", &["IGK-3"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(move |t| {
            let desk = Desk::open(t)?;
            let line = |act: &str| json!({ "do": act });
            let launch = |n: u8| json!({"do": "launch", "n": n});
            let round = [line("await_input"), line("ack"), line("complete")];
            let exit = json!({"do": "exit", "code": CODE});
            let script = |kind: &str| {
                let quiet = json!({"do": "await_input", "silent": true});
                let (first, second) = match kind {
                    // 標準エラーは、台本を替えない会話にだけ出す。「何も出さない」に当たるかが、変わり得る。
                    "再送" => (
                        vec![line("await_input"), json!({"do": "stderr", "text": LAST})],
                        None,
                    ),
                    "届いた" => (vec![line("await_input")], None),
                    "無言" => (vec![quiet], None),
                    _ => (vec![quiet.clone()], Some([quiet, exit.clone()])),
                };
                let mut lines = [&[launch(1)][..], &first, &[exit.clone(), launch(2)]].concat();
                if let Some(second) = second {
                    lines.extend(second);
                    lines.push(launch(3));
                }
                lines.extend([&round[..], &round].concat());
                lines
            };
            let mut talks: Vec<[Talk; 4]> = Vec::new();
            for provider in PROVIDERS {
                let talk =
                    |kind| desk.talk(&format!("{provider}の{kind}"), provider, &script(kind));
                let [a, b, c, d] = KINDS.map(talk);
                talks.push([a?, b?, c?, d?]);
            }
            // 会話が並んで進むので、同時に送り、毎回変わる記録の番号（`seq`）を残さない。
            let ops: Vec<String> = KINDS.iter().chain(&KINDS).map(|_| t.id()).collect();
            let sending = |(talk, op): (_, _)| -> Sending {
                let (talk, op): (&Talk, &String) = (talk, op);
                (format!("{}：入力", talk.folder), talk, op, TEXT)
            };
            let sendings: Vec<Sending> = talks.iter().flatten().zip(&ops).map(sending).collect();
            for call in desk.together(&sendings)? {
                fine(&call)?;
            }
            for talk in talks.iter().flatten() {
                desk.ended(&format!("{}：CLIの終わり", talk.folder), talk)?;
            }
            // Codexは、会話を開く前にも一度起動するので、起動では分けない。
            let heard = |label: &str, talk: &Talk| -> Step<Value> {
                let got = desk.heard(&format!("{}：{label}", talk.folder), talk, |_| true)?;
                Ok(list(&got.reply()?).flat_map(list).cloned().collect())
            };
            let read = |label: &str, talk: &Talk| -> Step<Value> {
                let label = format!("{}：{label}", talk.folder);
                fine(&desk.call(&label, "GET", &talk.at, None)?)
            };
            let resolve = |talk: &Talk, resend: bool| -> Step<()> {
                let label = format!("{}：決める", talk.folder);
                let body = json!({"turn": 1, "resend": resend});
                fine(&desk.change(&label, &format!("{}/resolve", talk.at), &t.id(), body)?)?;
                Ok(())
            };

            let mut seen: [Vec<Value>; 9] = Default::default();
            for [taken, again, ..] in &talks {
                let first = read("終わった後", taken)?;
                seen[0].push(json!([shown(&first), shown(&read("終わった後", again)?)]));
                let label = format!("{}：記録", again.folder);
                let events = desk.call(&label, "GET", &format!("{}/events", again.at), None)?;
                let events = fine(&events)?;
                let told = list(&events["events"]).filter_map(|one| {
                    let text = one["text"].as_str().filter(|text| text.contains(LAST))?;
                    Some(json!([one["turn"], text.contains(&CODE.to_string())]))
                });
                seen[1].push(told.collect());
                let label = format!("{}：次の入力", taken.folder);
                fine(&desk.send(&label, taken, &t.id(), NEXT)?)?;
            }
            // この間に、ほかの会話ではCLIを開き直して応答が終わるので、送るなら、もう送っている。
            for [_, again, ..] in &talks {
                resolve(again, true)?;
                desk.ended(&format!("{}：決めた後の終わり", again.folder), again)?;
            }
            for [taken, ..] in &talks {
                // 守りを外すと不明にならず、次の入力まで進む。
                let label = format!("{}：決める前", taken.folder);
                let now = desk.until(&label, &taken.at, |now| {
                    now["unknown"] == 1 || (now["sent"].is_null() && now["waiting"] == 0)
                })?;
                let now = now.reply()?;
                seen[2].push(json!([shown(&now), heard("決める前に届いたもの", taken)?]));
                if now["unknown"] == 1 {
                    resolve(taken, false)?;
                }
                desk.ended(&format!("{}：決めた後の終わり", taken.folder), taken)?;
            }
            let mut last = None;
            for [taken, again, quiet, twice] in &talks {
                for (at, talk) in [(3, taken), (5, again)] {
                    let label = format!("{}：届いた全部", talk.folder);
                    let got = desk.heard(&label, talk, |_| true)?;
                    let (call, rows) = turns(&desk, &format!("{}のTurn", talk.folder), talk)?;
                    // 続きを開けないときは、これまでの会話を渡す文が、入力の前に付く。どのCLIで付くかは見ない。
                    let (rest, _) = apart(&got.reply()?, &call.reply()?);
                    seen[at].push(list(&rest).flat_map(list).cloned().collect());
                    seen[at + 1].push(rows);
                }
                let (_, rows) = turns(&desk, &format!("{}のTurn", quiet.folder), quiet)?;
                seen[7].push(json!([heard("届いた全部", quiet)?, rows]));
                seen[8].push(heard("届いた全部", twice)?);
                last = Some(turns(&desk, &format!("{}のTurn", twice.folder), twice)?.0);
            }
            let last = last.ok_or("会話がない")?;
            let expected = [
                json!([[1, null, 0], [1, null, 0]]),
                json!([[1, true]]),
                json!([[1, null, 1], [TEXT]]),
                json!([TEXT, NEXT]),
                json!([decided, done(2, NEXT)]),
                json!([TEXT, TEXT]),
                json!([decided, done(2, TEXT)]),
                json!([[TEXT, TEXT], [done(1, TEXT)]]),
                json!([TEXT, TEXT]),
            ];
            for ((check, seen), expected) in CHECKS.into_iter().zip(seen).zip(expected) {
                t.check(check, &last, seen, both(expected));
            }
            Ok(())
        })
}
