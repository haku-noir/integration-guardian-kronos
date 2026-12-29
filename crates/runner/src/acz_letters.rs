//! ACZの会話どうしの、依頼、質問、答え、結果（S1）と、権限の範囲の外への操作（S3）のシナリオ。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の5章「依頼・質問・連絡」と、9章「送ってよいかの確かめ方」、
//! `docs/design.md` の決まりから書く。

use serde_json::{Value, json};

use crate::actor::list;

use crate::acz::turns;
use crate::desk::{Desk, Talk, fine};
use crate::letters::{acz, busy, launch, parts, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::trial::{Call, Step, Trial};

/// 答えが0でなかったコマンドは、断られたものとして数える。`[本文, 通ったか]`。
fn replies(done: &Value) -> Value {
    let reply = |row: &Value| {
        let argv: Vec<&Value> = list(&row["argv"]).collect();
        let at = argv.iter().position(|arg| **arg == "--body")?;
        let body = argv.get(at + 1)?;
        (*argv.get(1)? == "reply").then(|| json!([body, row["code"] == 0]))
    };
    list(done).filter_map(reply).collect()
}

/// `[番号, 状態, 理由]`。入力の文は、届いた文の方で見る。
fn numbered(desk: &Desk, talk: &Talk, label: &str) -> Step<(Call, Value)> {
    let (call, turns) = turns(desk, label, talk)?;
    let short = |turn: &Value| json!([turn[0], turn[1], turn[2]]);
    Ok((call, list(&turns).map(short).collect()))
}

/// 依頼した番号。
fn asked(done: &Value) -> Step<String> {
    let made = done[0]["reply"]["data"]["items"][0]["ref"].as_str();
    let id = made.and_then(|made| made.rsplit_once('/'));
    let id = id.ok_or_else(|| format!("依頼の番号がない: {done}"))?;
    Ok(id.1.to_owned())
}

const ASK: &str = "架空の頼み";
const MORE: [&str; 2] = ["架空の別の入力（送り手）", "架空の別の入力（受け手）"];

pub(crate) fn round_trip() -> Scenario {
    const CHECKS: [&str; 4] = [
        "受け手に届いた文",
        "送り手に届いた文",
        "番でない返信と、終わった後の返信",
        "Turnの一覧",
    ];
    let title = "依頼、質問、答え、結果が、番の順に、一度ずつ届き、番でない返信は断る";
    let done = |n: u8| json!([n, "completed", null]);
    let unguarded = Unguarded::new("受け手が、結果を返さない")
        .fault(
            &["会話の台本"],
            json!({"name": "結果を返さない", "product": "desk", "do": "go_around"}),
        )
        .falls(
            CHECKS[0],
            json!([
                ["依頼", "依頼", "送り手", "架空の依頼"],
                ["返信（答え）", "依頼", "送り手", "架空の答え"],
                ["催促", "依頼"],
                MORE[1]
            ]),
        )
        .falls(
            CHECKS[1],
            json!([
                ASK,
                ["返信（質問）", "依頼", "受け手", "架空の質問"],
                ["返信なし", "依頼"],
                MORE[0]
            ]),
        )
        .falls(
            CHECKS[2],
            json!([
                ["番でない答え", false],
                ["架空の答え", true],
                ["番でない答え二", false],
                ["終わった後の答え", false],
                ["架空の質問", true],
                ["番でない結果", false]
            ]),
        )
        .falls(
            CHECKS[3],
            json!([
                [done(1), done(2), done(3), done(4)],
                [done(1), done(2), done(3), done(4)]
            ]),
        );
    Scenario::draft("S1-acz-message", &["IGK-7"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(move |t| {
            let desk = Desk::open(t)?;
            let wait = |file: &str| json!({"do": "wait", "file": file});
            let reply = |kind: &str, body: &str| {
                let op = t.id();
                acz(&["reply", "<msg", "--as", kind, "--body", body, "--op", &op])
            };
            // 守りを外した流れでは、結果を返さず、何もしないコマンドにする。
            let result = |body: &str| {
                let mut line = reply("result", body);
                line["around"] = json!(["cmd", "/c", "exit 0"]);
                line
            };
            let op = t.id();
            let send = acz(&[
                "send",
                "--to",
                "<to",
                "--kind",
                "request",
                "--body",
                "架空の依頼",
                "--op",
                &op,
            ]);
            // 番を持たないときの返信を確かめるため、相手が先に進まないよう、合図を待って進める。
            let sender = launch(
                1,
                &[
                    turn(&[send, wait("msg"), reply("answer", "番でない答え")]),
                    turn(&[
                        wait("go-answer"),
                        reply("answer", "架空の答え"),
                        reply("answer", "番でない答え二"),
                    ]),
                    turn(&[reply("answer", "終わった後の答え")]),
                ],
            );
            let receiver = launch(
                2,
                &[
                    turn(&[
                        wait("go-question"),
                        reply("question", "架空の質問"),
                        reply("result", "番でない結果"),
                    ]),
                    turn(&[
                        wait("go-result"),
                        result("架空の結果"),
                        result("終わった後の結果"),
                    ]),
                ],
            );
            let a = desk.talk("会話", "claude", &[sender, receiver].concat())?;
            let b = desk.beside("受け手の会話を作る", &a, "codex", None)?;
            t.plant("work/会話/to", b.id())?;
            fine(&desk.send("送り手に頼む", &a, &t.id(), ASK)?)?;
            let count = |n: usize| move |done: &Value| list(done).count() >= n;
            let first = desk.ran("依頼を出す", &a, count(1))?;
            let msg = asked(&first.reply()?)?;
            t.plant("work/会話/msg", &msg)?;
            desk.ran("番でない答えを試す", &a, count(2))?;
            t.put("会話", "go-question")?;
            desk.ran("質問して、番でない結果を試す", &a, count(4))?;
            t.put("会話", "go-answer")?;
            desk.ran("答えて、番でない答えを試す", &a, count(6))?;
            t.put("会話", "go-result")?;
            let turned = format!("{}/turns", a.at);
            desk.until("送り手が、終わりを受け取る", &turned, |now| {
                let turns = list(&now["turns"]);
                turns.filter(|turn| turn["state"] == "completed").count() >= 3
            })?;
            desk.ended("送り手の応答が終わる", &a)?;
            desk.ended("受け手の応答が終わる", &b)?;
            // 余分な応答が始まらないことは、入力を1つ足して、応答がその分だけ増えることで見る。
            fine(&desk.send("送り手に別の入力を足す", &a, &t.id(), MORE[0])?)?;
            fine(&desk.send("受け手に別の入力を足す", &b, &t.id(), MORE[1])?)?;
            desk.ended("足した後、送り手の応答が終わる", &a)?;
            desk.ended("足した後、受け手の応答が終わる", &b)?;

            let got = desk.got("届いた文", &a, |got| {
                let has = |of: &str, text: &str| got[of].to_string().contains(text);
                has("claude", MORE[0]) && has("codex", MORE[1])
            })?;
            let texts = got.reply()?;
            let names = [
                (msg, "依頼"),
                (a.id().to_owned(), "送り手"),
                (b.id().to_owned(), "受け手"),
            ];
            let expected = json!([
                ["依頼", "依頼", "送り手", "架空の依頼"],
                ["返信（答え）", "依頼", "送り手", "架空の答え"],
                MORE[1]
            ]);
            t.check(CHECKS[0], &got, parts(&texts["codex"], &names), expected);
            let expected = json!([
                ASK,
                ["返信（質問）", "依頼", "受け手", "架空の質問"],
                ["返信（結果）", "依頼", "受け手", "架空の結果"],
                MORE[0]
            ]);
            t.check(CHECKS[1], &got, parts(&texts["claude"], &names), expected);

            let commands = desk.ran("動かしたコマンド", &a, |_| true)?;
            let expected = json!([
                ["番でない答え", false],
                ["架空の答え", true],
                ["番でない答え二", false],
                ["終わった後の答え", false],
                ["架空の質問", true],
                ["番でない結果", false],
                ["架空の結果", true],
                ["終わった後の結果", false]
            ]);
            let replied = replies(&commands.reply()?);
            t.check(CHECKS[2], &commands, replied, expected);

            let (_, sent) = numbered(&desk, &a, "送り手のTurn")?;
            let (last, received) = numbered(&desk, &b, "受け手のTurn")?;
            let both = json!([sent, received]);
            let expected = json!([
                [done(1), done(2), done(3), done(4)],
                [done(1), done(2), done(3)]
            ]);
            t.check(CHECKS[3], &last, both, expected);
            Ok(())
        })
}

/// 会話 `to` を指す、停止、依頼、質問、連絡、様子。`to` は、番号を書いたファイルの名前。
fn reaching(t: &Trial, to: &str) -> [Value; 5] {
    let to = format!("<{to}");
    let send = |kind: &str, body: &str| {
        let op = t.id();
        acz(&[
            "send", "--to", &to, "--kind", kind, "--body", body, "--op", &op,
        ])
    };
    [
        acz(&["thread", "stop", &to, "--op", &t.id()]),
        send("request", "架空の依頼"),
        send("question", "架空の問い"),
        send("notice", "架空の連絡"),
        acz(&["thread", "status", &to]),
    ]
}

/// 答えの種類。通れば `ok`、断られれば、そのコード。
fn answer(row: &Value) -> Value {
    if row["code"] == 0 {
        json!("ok")
    } else {
        row["reply"]["error"]["code"].clone()
    }
}

pub(crate) fn out_of_reach() -> Scenario {
    const CHECKS: [&str; 6] = [
        "範囲の外の会話への、停止と送信の答え",
        "範囲の外の会話の様子",
        "ない会話への答え",
        "ない会話への答えは、番号のほかに違わない",
        "相手のCLIに届いた文",
        "相手の会話のTurn",
    ];
    let title = "権限の範囲の外の会話と、ない会話への、停止と送信は断り、何も届かない";
    let unguarded = Unguarded::new("相手を、権限の範囲の中の会話にする")
        .fault(
            &["会話の台本"],
            json!({"name": "範囲の中の会話を指す", "product": "desk", "do": "go_around"}),
        )
        .falls(CHECKS[0], json!(["ok", "ok", "ok", "ok"]))
        .falls(
            CHECKS[4],
            json!([[], [["依頼", "依頼", "呼ぶ会話", "架空の依頼"]]]),
        )
        .falls(
            CHECKS[5],
            json!([[], [[1, "sent", null], [2, "waiting", null]]]),
        );
    Scenario::draft("S3-acz-message", &["IGK-6"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(move |t| {
            let desk = Desk::open(t)?;
            // 守りを外した流れでは、同じ作業場所の会話を指す。
            let mut far = reaching(t, "far");
            for (line, near) in far.iter_mut().zip(reaching(t, "near")) {
                line["around"] = near["argv"].clone();
            }
            // 依頼が通ったときに、相手が受け取るまで、続きを待つ。
            let go = [json!({"do": "wait", "file": "go"})];
            let calls = [&far[..2], &go, &far[2..]].concat();
            let missing = [reaching(t, "missing"), reaching(t, "other-missing")].concat();
            let caller = launch(1, &[turn(&[calls, missing].concat())]);
            let near = launch(2, &[busy(&[])]);
            let b = desk.talk("会話", "codex", &[caller, near].concat())?;
            let permissions = json!(["same_workspace"]);
            let wide = desk.profile(
                "広い",
                json!({"instruct": permissions, "contact": permissions, "stop": permissions}),
            )?;
            let a = desk.beside("呼ぶ会話を作る", &b, "claude", Some(&wide))?;
            let outside = desk.talk("外", "claude", &launch(1, &[]))?;
            let ids = [t.id(), t.id()];
            for (name, id) in [
                ("far", outside.id()),
                ("near", b.id()),
                ("missing", &ids[0]),
                ("other-missing", &ids[1]),
            ] {
                t.plant(&format!("work/会話/{name}"), id)?;
            }
            fine(&desk.send("呼ぶ会話に頼む", &a, &t.id(), ASK)?)?;
            let count = |n: usize| move |done: &Value| list(done).count() >= n;
            let first = desk.ran("停止と依頼を試す", &a, count(2))?;
            let done = first.reply()?;
            let mut names = vec![(a.id().to_owned(), "呼ぶ会話")];
            if done[1]["code"] == 0 {
                names.push((asked(&json!([done[1]]))?, "依頼"));
                desk.got("相手が依頼を受け取る", &a, |got| {
                    !got["codex"][0].is_null()
                })?;
            }
            t.put("会話", "go")?;
            desk.ended("呼ぶ会話の応答が終わる", &a)?;

            let commands = desk.ran("動かしたコマンド", &a, |_| true)?;
            let done: Vec<Value> = list(&commands.reply()?).cloned().collect();
            if done.len() != 15 {
                return Err(format!("コマンドの数が違う: {}", done.len()));
            }
            let answers = |rows: &[Value]| rows.iter().map(answer).collect::<Value>();
            let refused = json!(vec!["not_permitted"; 4]);
            t.check(CHECKS[0], &commands, answers(&done[..4]), refused);
            let status = &done[4];
            let shown = list(&status["reply"]["data"]["items"]).count();
            t.check(
                CHECKS[1],
                &commands,
                json!([answer(status), shown]),
                json!(["ok", 1]),
            );
            let gone = [answers(&done[5..10]), answers(&done[10..])];
            let none = json!(vec!["not_found"; 5]);
            t.check(CHECKS[2], &commands, json!(gone), json!([none, none]));
            // 渡した番号を除けば、2つの「ない会話」への答えは、同じ。
            let plain = |rows: &[Value], id: &str| -> Vec<String> {
                let error = |row: &Value| row["reply"]["error"].to_string().replace(id, "番号");
                rows.iter().map(error).collect()
            };
            let same = plain(&done[5..10], &ids[0]) == plain(&done[10..], &ids[1]);
            t.check(CHECKS[3], &commands, same, true);

            let far = desk.got("範囲の外の会話に届いた文", &outside, |_| true)?;
            let near = desk.got("同じ作業場所の会話に届いた文", &a, |_| true)?;
            let got = json!([
                parts(&far.reply()?["claude"], &names),
                parts(&near.reply()?["codex"], &names)
            ]);
            t.check(CHECKS[4], &near, got, json!([[], []]));
            // 受け手の応答は終わらない。ACZは actual_model を送った後で書くので、入るのを待ってから読む。
            desk.settled(
                "受け手の送信の終わり",
                &format!("{}/turns", b.at),
                |now| {
                    list(&now["turns"])
                        .all(|one| one["state"] != "sent" || one["actual_model"].is_string())
                },
            )?;
            let (_, far) = numbered(&desk, &outside, "範囲の外の会話のTurn")?;
            let (last, near) = numbered(&desk, &b, "同じ作業場所の会話のTurn")?;
            t.check(CHECKS[5], &last, json!([far, near]), json!([[], []]));
            Ok(())
        })
}
