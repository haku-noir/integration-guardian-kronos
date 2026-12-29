//! ACZだけのシナリオ。本物のサーバーを、画面が使う口で動かし、偽のプロバイダに届いたものを数える。
//!
//! 期待の値は、約束（`COMMON-CONTRACT.md` の3章と8章）と、ACZの `docs/DESIGN.md`、`docs/DETAIL.md` から書く。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_crowd::crowded;
use crate::acz_decisions;
use crate::acz_decisions_restored;
use crate::acz_decisions_withheld;
use crate::acz_down;
use crate::acz_erased;
use crate::acz_erasure;
use crate::acz_erasure_command;
use crate::acz_erasure_killed;
use crate::acz_erasure_unsure;
use crate::acz_exit::exited;
use crate::acz_freeze::{frozen, killed};
use crate::acz_kbp_restore;
use crate::acz_late;
use crate::acz_origin;
use crate::acz_place;
use crate::acz_place_codex;
use crate::acz_products::{linked, touched};
use crate::acz_push::{granted, pushed};
use crate::acz_push_found::found;
use crate::acz_push_killed;
use crate::acz_reread_late;
use crate::acz_restore;
use crate::acz_restore_erased;
use crate::acz_resume;
use crate::acz_same_turn;
use crate::acz_set_partial;
use crate::acz_set_restored;
use crate::acz_sources;
use crate::acz_succeed;
use crate::acz_switch;
use crate::acz_task;
use crate::acz_task_held;
use crate::acz_tighten;
use crate::acz_turn_lost;
use crate::acz_unlinked;
use crate::acz_unread;
use crate::acz_withheld;
use crate::acz_worktree;
use crate::desk::{Desk, Talk, fine};
use crate::fake;
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::trial::{Call, Step};
use crate::{acz_letters, acz_letters_killed};

pub fn all() -> Vec<Scenario> {
    let mut all = vec![
        input_resent(),
        server_killed(),
        cut_once(),
        exited(),
        crowded(),
        touched(),
        pushed(),
        granted(),
        found(),
        frozen(),
        killed(),
    ];
    all.extend(acz_push_killed::all());
    all.extend([acz_letters::round_trip(), acz_letters::out_of_reach()]);
    all.extend([acz_letters_killed::saved(), acz_letters_killed::midway()]);
    all.extend(acz_switch::all());
    all.extend(acz_tighten::all());
    all.extend(acz_unlinked::all());
    all.extend(acz_restore::all());
    all.extend(acz_resume::all());
    all.extend(acz_withheld::all());
    all.extend(acz_worktree::all());
    all.extend(acz_unread::all());
    all.extend(acz_succeed::all());
    all.extend(acz_sources::all());
    all.push(crate::acz_source_pending::scenario(false));
    all.push(crate::acz_source_pending::scenario(true));
    all.push(crate::acz_session_rebuild::scenario());
    all.push(acz_origin::scenario());
    all.push(acz_place::scenario());
    all.push(acz_place_codex::scenario());
    all.push(acz_same_turn::scenario());
    all.push(crate::kbp_cycle::scenario(false));
    all.push(crate::kbp_cycle::scenario(true));
    all.push(acz_turn_lost::scenario());
    all.push(acz_erased::scenario());
    all.push(acz_decisions::scenario());
    all.push(acz_decisions_withheld::scenario());
    all.push(acz_decisions_restored::scenario());
    all.push(acz_erasure::scenario());
    all.push(acz_erasure_command::scenario());
    all.push(acz_erasure_killed::scenario());
    all.push(acz_erasure_unsure::scenario());
    all.push(acz_kbp_restore::scenario());
    all.extend(acz_task::all());
    all.extend(acz_task_held::all());
    all.extend(acz_down::all());
    all.extend(acz_late::all());
    all.push(acz_reread_late::scenario());
    all.push(acz_restore_erased::scenario());
    all.push(linked());
    all.push(acz_set_restored::scenario());
    all.push(acz_set_partial::scenario());
    all.push(crate::acz_set_earlier::scenario());
    all
}

const TEXT: &str = "架空の一覧を作る";

/// 口の返事にある、変わった対象の参照。
pub(crate) fn made(reply: &Value) -> &Value {
    &reply["items"][0]["ref"]
}

/// Turnごとの、番号、状態、終わったわけ、入力の文。
pub(crate) fn turns(desk: &Desk, label: &str, talk: &Talk) -> Step<(Call, Value)> {
    let call = desk.call(label, "GET", &format!("{}/turns", talk.at), None)?;
    let reply = fine(&call)?;
    if reply["more"] != false {
        return Err(format!("Turnの一覧に、続きがある: {reply}"));
    }
    let texts = |turn: &Value| -> Vec<Value> {
        let inputs = list(&turn["inputs"]);
        inputs.map(|input| input["body"].clone()).collect()
    };
    let turn = |turn: &Value| json!([turn["number"], turn["state"], turn["why"], texts(turn)]);
    let turns = list(&reply["turns"]).map(turn).collect();
    Ok((call, turns))
}

/// 前の応答が途中で終わったことを、伝える文。文の全体は、設計で決まっていない。
const CUT: &str = "途中で終わ";
/// 新しいSessionで続けるときに渡す文。プロバイダ側の番号を保存する前に落ちたら、続きを開けないので、これまでの
/// 会話を渡す（`DETAIL.md` の8章「新しいSessionで続けるとき」）。今回の依頼は、終わりに置く。
const HANDOVER: &str = "引き継ぎ";

/// 届いた文から、画面の口が「添えた文」と示すもの（`added`）を、前から1つずつ除く。
///
/// 返すのは、除いた残り（起動ごと）と、Turnごとの添えた文。残りが利用者の文だけなら、添えた文は、
/// 入力の前にあり、口で示した数だけ届いている。
pub(crate) fn apart(heard: &Value, turns: &Value) -> (Value, Value) {
    let mut added = list(&turns["turns"]).map(|turn| &turn["added"]);
    let mut rest = |text: &Value| {
        let mut rest = text.as_str().unwrap_or_default();
        for one in added.next().into_iter().flat_map(list) {
            let after = one.as_str().and_then(|one| rest.strip_prefix(one));
            rest = after.map_or(rest, str::trim_start);
        }
        json!(rest)
    };
    let mut launch = |texts: &Value| list(texts).map(&mut rest).collect::<Value>();
    let rest = list(heard).map(&mut launch).collect();
    let name = |one: &Value| match one.as_str() {
        Some(text) if text.contains("今回の依頼") => json!(HANDOVER),
        Some(text) if text.contains(CUT) => json!(CUT),
        _ => one.clone(),
    };
    let names = |turn: &Value| list(&turn["added"]).map(name).collect::<Value>();
    (rest, list(&turns["turns"]).map(names).collect())
}

/// 同じ操作IDと同じ文で送り直し、送り直しと分かり、初めと同じ対象を返すかを見る。
fn resend(desk: &Desk, label: &str, talk: &Talk, op: &str, first: &Value) -> Step<(Call, Value)> {
    let call = desk.send(label, talk, op, TEXT)?;
    let reply = fine(&call)?;
    let same = json!([reply["again"], made(&reply) == first]);
    Ok((call, same))
}

/// 入力の返事が届かず、応答の途中と、終わった後に、同じ操作IDで送り直す（ACZ-2、ACZ-56）。
fn input_resent() -> Scenario {
    const CHECKS: [&str; 4] = [
        "送り直しの答え",
        "終わった後の送り直しの答え",
        "プロバイダに届いた入力",
        "Turnの一覧",
    ];
    let title = "入力の返事が届かず、応答の途中と、終わった後に、同じ操作IDで送り直す";
    let done = |number| json!([number, "completed", null, [TEXT]]);
    let unguarded = Unguarded::new("送り直しの操作IDを新しくする")
        .fault(
            &["送り直し"],
            json!({"name": "操作IDを作り直す", "product": "desk", "do": "new_op"}),
        )
        .falls(CHECKS[0], json!([false, false]))
        .falls(CHECKS[2], json!([[TEXT, TEXT]]))
        .falls(CHECKS[3], json!([done(1), done(2)]));
    Scenario::draft("S7-acz-input", &["IGK-3"], title)
        .uses(&["acz"])
        .fault(
            &["1回目"],
            json!({"name": "返事を捨てる", "product": "desk", "do": "drop_reply"}),
        )
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(move |t| {
            let desk = Desk::open(t)?;
            let round = |text: &str| {
                let say = json!({"do": "say", "text": text});
                let wait = json!({"do": "wait", "file": "go"});
                [
                    json!({"do": "await_input"}),
                    json!({"do": "ack"}),
                    wait,
                    say,
                    json!({"do": "complete"}),
                ]
            };
            let script = [round("一つめ"), round("二つめ"), round("三つめ")].concat();
            let talk = desk.talk("会話", "claude", &script)?;
            let op = t.id();
            let first = desk.send("1回目", &talk, &op, TEXT)?;
            let first = made(&first.real_reply()?).clone();
            // 待っている間に送り直すと、守りを外したときに、1つのTurnにまとまることがある。
            desk.heard("1回目が届く", &talk, |heard| *heard == json!([[TEXT]]))?;
            let again = |label: &str, check: &str| -> Step<()> {
                let (call, same) = resend(&desk, label, &talk, &op, &first)?;
                t.check(check, &call, same, json!([true, true]));
                Ok(())
            };
            again("送り直し", CHECKS[0])?;
            t.put(&talk.folder, "go")?;
            desk.ended("応答の終わり", &talk)?;
            again("終わった後の送り直し", CHECKS[1])?;
            desk.ended("送り直した後の終わり", &talk)?;
            let heard = desk.heard("届いた入力", &talk, |_| true)?;
            t.check(CHECKS[2], &heard, heard.reply()?, json!([[TEXT]]));
            let (call, turns) = turns(&desk, "Turnを読む", &talk)?;
            t.check(CHECKS[3], &call, turns, json!([done(1)]));
            Ok(())
        })
}

/// 応答の途中でサーバーだけを強制終了し、始め直す（ACZ-1、2、7、8、10。`DETAIL.md` の4章「サーバーが
/// 落ちたとき」）。受領の前の会話と、受領の後で待ちの入力もある会話を、1回の強制終了で見る。
fn server_killed() -> Scenario {
    const NEXT: &str = "架空の続きを頼む";
    const CHECKS: [&str; 11] = [
        "受領の前：届いたか分からないと示す",
        "受領の前：始め直しただけでは送らない",
        "受領の前：送り直しの答え",
        "受領の前：決めた後に届いた入力",
        "受領の前：決めた後のTurn",
        "受領の後：送り直しの答え",
        "受領の後：届いた入力",
        "受領の後：Turn",
        "利用者への知らせ",
        "受領の前：添えた文",
        "受領の後：添えた文",
    ];
    let title = "応答の途中で、サーバーを強制終了し、始め直してから、同じ操作IDで送り直す";
    let turn = |n: u8, state: &str, why: Option<&str>, text: &str| json!([n, state, why, [text]]);
    let decided = turn(1, "interrupted", Some("decided"), TEXT);
    let unguarded = Unguarded::new("始め直した後の送り直しの操作IDを新しくする")
        .fault(
            &["前の送り直し"],
            json!({"name": "操作IDを作り直す", "product": "desk", "do": "new_op"}),
        )
        .falls(CHECKS[2], json!([false, false]))
        .falls(CHECKS[3], json!([[TEXT], [TEXT, NEXT]]))
        .falls(
            CHECKS[4],
            json!([
                decided,
                turn(2, "completed", None, TEXT),
                turn(3, "completed", None, NEXT)
            ]),
        )
        .falls(CHECKS[9], json!([[], [HANDOVER], []]));
    Scenario::draft("S7-acz-killed", &["IGK-3", "IGK-8"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(move |t| {
            let desk = Desk::open(t)?;
            let line = |act: &str| json!({ "do": act });
            let say = json!({"do": "say", "text": "始めます"});
            let launch = |n: u8| json!({"do": "launch", "n": n});
            let round = [
                line("await_input"),
                line("ack"),
                say.clone(),
                line("complete"),
            ];
            let after = [&[launch(2)][..], &round, &round].concat();
            let unread = [&[launch(1), line("await_input"), line("hold")][..], &after].concat();
            let read = [
                launch(1),
                line("await_input"),
                line("ack"),
                say,
                line("hold"),
            ];
            let before = desk.talk("前", "claude", &unread)?;
            let later = desk.talk("後", "claude", &[&read[..], &after].concat())?;
            let (op, other) = (t.id(), t.id());
            let first = made(&fine(&desk.send("前の入力", &before, &op, TEXT)?)?).clone();
            desk.heard("前の入力が届く", &before, |heard| {
                *heard == json!([[TEXT]])
            })?;
            let second = made(&fine(&desk.send("後の入力", &later, &other, TEXT)?)?).clone();
            // 発言が保存されてから落とす。保存の前では、残る発言が毎回変わる。
            desk.until(
                "後の応答が始まる",
                &format!("{}/events", later.at),
                |now| list(&now["events"]).any(|event| event["kind"] == "agent"),
            )?;
            fine(&desk.send("後の待ちの入力", &later, &t.id(), NEXT)?)?;
            // 会話ごとの知らせ。会話、種類、応答の状態、Turnの番号。
            let notices = |label: &str| {
                let call = desk.call(label, "GET", "/api/v1/notices", None)?;
                let name = |id: &Value| {
                    let of = |talk: &Talk| id.as_str().is_some_and(|id| talk.at.ends_with(id));
                    [(&before, "前"), (&later, "後")].map(|(talk, name)| of(talk).then_some(name))
                };
                let row = |one: &Value| {
                    let name = name(&one["thread"]).into_iter().flatten().next();
                    json!([name, one["kind"], one["body"]["state"], one["body"]["turn"]])
                };
                let mut rows: Vec<Value> = list(&fine(&call)?["notices"]).map(row).collect();
                rows.sort_by_key(Value::to_string);
                Step::Ok((call, rows))
            };
            let (_, none) = notices("落とす前の知らせ")?;
            desk.kill()?;
            desk.restart("始め直す")?;
            let (_, crashed) = notices("始め直した後の知らせ")?;

            let now = desk.call("前の会話を読む", "GET", &before.at, None)?;
            let shown = fine(&now)?;
            let shown = json!([shown["unknown"], shown["sent"], shown["waiting"]]);
            t.check(CHECKS[0], &now, shown, json!([1, null, 0]));
            desk.ended("後の待ちの入力が終わる", &later)?;
            let heard = desk.heard("前に届いた入力", &before, |_| true)?;
            t.check(CHECKS[1], &heard, heard.reply()?, json!([[TEXT]]));
            for (label, talk, op, first, check) in [
                ("前の送り直し", &before, &op, first, CHECKS[2]),
                ("後の送り直し", &later, &other, second, CHECKS[5]),
            ] {
                let (call, same) = resend(&desk, label, talk, op, &first)?;
                t.check(check, &call, same, json!([true, true]));
            }
            // 利用者が「届いたものとする」と決めると、待っている入力が進む。
            let body = json!({"turn": 1, "resend": false});
            let path = format!("{}/resolve", before.at);
            fine(&desk.change("届いたものとする", &path, &t.id(), body)?)?;
            desk.ended("決めた後の終わり", &before)?;
            fine(&desk.send("前の続き", &before, &t.id(), NEXT)?)?;
            for (name, talk, number, expected, added, cut) in [
                (
                    "前",
                    &before,
                    3,
                    json!([decided, turn(2, "completed", None, NEXT)]),
                    CHECKS[9],
                    json!([[], [HANDOVER]]),
                ),
                (
                    "後",
                    &later,
                    6,
                    json!([
                        turn(1, "interrupted", Some("server_crash"), TEXT),
                        turn(2, "completed", None, NEXT)
                    ]),
                    CHECKS[10],
                    json!([[], [CUT]]),
                ),
            ] {
                desk.ended(&format!("{name}の全部の終わり"), talk)?;
                let heard = desk.heard(&format!("{name}に届いた全部"), talk, |_| true)?;
                let (call, turns) = turns(&desk, &format!("{name}のTurn"), talk)?;
                let (rest, noted) = apart(&heard.reply()?, &call.reply()?);
                t.check(CHECKS[number], &heard, rest, json!([[TEXT], [NEXT]]));
                t.check(added, &heard, noted, cut);
                t.check(CHECKS[number + 1], &call, turns, expected);
            }
            // Turnごとに一度だけ。送り直しと、利用者が決めたことでは増えない。
            let (call, last) = notices("終わりの知らせ")?;
            let once = json!([
                ["前", "turn_ended", "unknown", 1],
                ["後", "turn_ended", "interrupted", 1]
            ]);
            t.check(
                CHECKS[8],
                &call,
                json!([none, crashed, last]),
                json!([[], once, once]),
            );
            Ok(())
        })
}

/// 前の応答が途中で終わったことは、次の入力にだけ添える（`DETAIL.md` の4章「途中で終わったことは、わけを
/// 問わず添える」）。待ちの入力はなく、落ちた後に送る。受領の前に落ちた会話には、添えない。
///
/// 添えた入力が、受領の前に失われたら、読まれたか分からないので、もう一度送るときにも添える。受領した後の
/// 入力には、添えない。10分以内に2回落とすと会話が止まるので、2回目は、CLIだけが終わる。
///
/// ACZに添えるのをやめさせる口はないので、守りを外す代わりに、落とす前に応答を終わらせる。添える訳が
/// なくなり、文が消えれば、この確かめは、文があることを見分けている。
fn cut_once() -> Scenario {
    const TEXTS: [&str; 3] = [TEXT, "架空の続きを頼む", "架空の仕上げを頼む"];
    const CHECKS: [&str; 9] = [
        "受領の前：添えた文",
        "受領の前：届いた入力",
        "受領の前：Turn",
        "受領の後：添えた文",
        "受領の後：届いた入力",
        "受領の後：Turn",
        "添えた入力が失われる：添えた文",
        "添えた入力が失われる：届いた入力",
        "添えた入力が失われる：Turn",
    ];
    let title =
        "応答の途中で落とし、始め直した後に送る。途中で終わったことは、受領されるまで添える";
    let turns_of = |state: &str, why: Option<&str>| {
        let turn = |n: usize, state, why| json!([n, state, why, [TEXTS[n - 1]]]);
        let done = |n| turn(n, "completed", None);
        json!([turn(1, state, why), done(2), done(3)])
    };
    // 2つ目の入力が失われ、もう一度送る。
    let lost = |state: &str, why: Option<&str>| {
        json!([
            [1, state, why, [TEXTS[0]]],
            [2, "interrupted", "decided", [TEXTS[1]]],
            [3, "completed", null, [TEXTS[1]]],
            [4, "completed", null, [TEXTS[2]]]
        ])
    };
    let unguarded = Unguarded::new("落とす前に、応答を終わらせる")
        .fault(
            &["後の台本", "再の台本"],
            json!({"name": "応答を終わらせる", "product": "desk", "do": "finish"}),
        )
        .falls(CHECKS[3], json!([[], [], []]))
        .falls(CHECKS[5], turns_of("completed", None))
        .falls(CHECKS[6], json!([[], [], [], []]))
        .falls(CHECKS[8], lost("completed", None));
    Scenario::draft("S7-acz-cut", &["IGK-3"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(move |t| {
            let desk = Desk::open(t)?;
            desk.overlapping();
            let line = |act: &str| json!({ "do": act });
            let launch = |n: u8| json!({"do": "launch", "n": n});
            let round = [line("await_input"), line("ack"), line("complete")];
            let after = [&[launch(2)][..], &round, &round].concat();
            let said = "架空の途中の文";
            let say = json!({"do": "say", "text": said});
            let read = [
                launch(1),
                line("await_input"),
                line("ack"),
                say,
                line("hold"),
            ];
            let unread = [launch(1), line("await_input"), line("hold")];
            let before = desk.talk("前", "claude", &[&unread[..], &after].concat())?;
            let later = desk.talk("後", "claude", &[&read[..], &after].concat())?;
            let exit = json!({"do": "exit", "code": 1});
            let ends = [launch(2), line("await_input"), exit, launch(3)];
            let script = [&read[..], &ends, &round, &round].concat();
            let again = desk.talk("再", "claude", &script)?;
            for (name, talk) in [("前", &before), ("後", &later), ("再", &again)] {
                fine(&desk.send(&format!("{name}の入力"), talk, &t.id(), TEXT)?)?;
            }
            desk.heard("前の入力が届く", &before, |heard| {
                *heard == json!([[TEXT]])
            })?;
            // 受領して止まるか、守りを外して応答が終わるまで。
            for (name, talk) in [("後", &later), ("再", &again)] {
                let label = format!("{name}の応答が、落とす所まで進む");
                desk.until(&label, &format!("{}/turns", talk.at), |now| {
                    let turn = &now["turns"][0];
                    let held = fake::holds(t.place, &talk.folder) == Ok(true);
                    turn["state"] == "completed" || (held && !turn["received_at"].is_null())
                })?;
                // 記録は届いた順に残る。途中の文が残れば、先に届いたプロバイダ側の番号も残っていて、続きを
                // 開ける。残る前に落とすと、続きの代わりに、引き継ぎの文になる。
                let label = format!("{name}の途中の文が、記録に残る");
                desk.until(&label, &format!("{}/events", talk.at), |now| {
                    now.to_string().contains(said)
                })?;
            }
            desk.kill()?;
            desk.restart("始め直す")?;
            let path = format!("{}/resolve", before.at);
            let body = json!({"turn": 1, "resend": false});
            fine(&desk.change("届いたものとする", &path, &t.id(), body)?)?;
            for (name, talk, checks, heard, first, noted) in [
                (
                    "前",
                    &before,
                    &CHECKS[..3],
                    json!([[TEXT], TEXTS[1..]]),
                    turns_of("interrupted", Some("decided")),
                    json!([[], [HANDOVER], []]),
                ),
                (
                    "後",
                    &later,
                    &CHECKS[3..6],
                    json!([[TEXT], TEXTS[1..]]),
                    turns_of("interrupted", Some("server_crash")),
                    json!([[], [CUT], []]),
                ),
                (
                    "再",
                    &again,
                    &CHECKS[6..],
                    json!([[TEXT], [TEXTS[1]], TEXTS[1..]]),
                    lost("interrupted", Some("server_crash")),
                    json!([[], [CUT], [CUT], []]),
                ),
            ] {
                for (n, text) in TEXTS.iter().enumerate().skip(1) {
                    fine(&desk.send(&format!("{name}の{}回目", n + 1), talk, &t.id(), text)?)?;
                    desk.ended(&format!("{name}の{}回目の終わり", n + 1), talk)?;
                    if (name, n) == ("再", 1) {
                        let path = format!("{}/resolve", talk.at);
                        let body = json!({"turn": 2, "resend": true});
                        fine(&desk.change("もう一度送る", &path, &t.id(), body)?)?;
                        desk.ended("もう一度送った後の終わり", talk)?;
                    }
                }
                let got = desk.heard(&format!("{name}に届いた全部"), talk, |_| true)?;
                let (call, turns) = turns(&desk, &format!("{name}のTurn"), talk)?;
                let (rest, words) = apart(&got.reply()?, &call.reply()?);
                t.check(checks[0], &got, words, noted);
                t.check(checks[1], &got, rest, heard);
                t.check(checks[2], &call, turns, first);
            }
            Ok(())
        })
}

/// 添えた文が、入力の後にある、口で示した数より多い、別の文である、のどれも見分ける。
#[test]
fn only_a_shown_note_before_the_input_is_taken_away() {
    let note = "前の応答は、途中で終わっている";
    let split = |heard: String, added: Value| {
        let (rest, noted) = apart(&json!([[], [heard]]), &json!({"turns": [{"added": added}]}));
        (rest[1][0].clone(), noted[0].clone())
    };
    let good = format!("{note}\n\n入力");
    assert_eq!(
        split(good.clone(), json!([note])),
        (json!("入力"), json!([CUT]))
    );
    assert_eq!(split("入力".into(), json!([])), (json!("入力"), json!([])));
    for (heard, added) in [
        (good.clone(), json!([])),
        (format!("{note}\n{good}"), json!([note])),
        (format!("入力\n{note}"), json!([note])),
    ] {
        assert_ne!(split(heard, added).0, json!("入力"));
    }
    assert_eq!(split(good, json!(["ほかの文"])).1, json!(["ほかの文"]));
    // これまでの会話を渡す文にも、途中で終わったことが入る。
    let whole = format!("（Turn 1 は、{note}）\n\n## 今回の依頼（指示）");
    let heard = format!("{whole}\n入力");
    assert_eq!(
        split(heard, json!([whole])),
        (json!("入力"), json!([HANDOVER]))
    );
}
