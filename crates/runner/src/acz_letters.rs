//! ACZの会話どうしの、依頼、質問、答え、結果のシナリオ（S1）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の5章「依頼・質問・連絡」と、9章「送ってよいかの確かめ方」、
//! `docs/design.md` の決まりから書く。

use serde_json::{Value, json};

use crate::actor::list;

use crate::acz::turns;
use crate::desk::{Desk, Talk, fine};
use crate::letters::{acz, launch, parts, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::trial::{Call, Step};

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
