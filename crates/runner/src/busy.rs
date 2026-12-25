//! 混み合って断られた操作を、同じ操作IDで送り直すシナリオ（S10、約束の1章と3章）。
//!
//! 製品が変更の間に取る鍵を進行役が持ち、本物に `busy` と答えさせる。`busy` の直後に操作IDを替えても、
//! 断られた操作は残らないので、数は変わらない。だから、送り直しが成功した返事を捨て、もう一度送る。

use serde_json::{Value, json};

use crate::crowd::actors;
use crate::plan::Unguarded;
use crate::restore::{bodies, told};
use crate::scenario::Scenario;
use crate::scenarios::{Stage, made};
use crate::trial::Step;

const CHECKS: [&str; 6] = [
    "起票：鍵が空かない間の答え",
    "起票：もう一度送った答え",
    "投入：鍵が空かない間の答え",
    "投入：もう一度送った答え",
    "残った起票",
    "残った投入",
];
const TASK: &str = "架空の作業";
const ENTRY: &str = "架空の気づき";

pub(crate) fn refused() -> Scenario {
    let title = "混み合って `busy` で断られた後、返事を1回失いながら、同じ操作IDで送り直す";
    let lost = |name: &str, product: &str, op: &str| json!({"name": name, "product": product, "op": op, "nth": 2, "do": "drop_reply"});
    let new = |name: &str, product: &str, op: &str| {
        json!({"name": name, "product": product, "op": op, "nth": 3, "do": "rewrite_call",
               "args": {"set": {"--op": "new"}}})
    };
    let unguarded = Unguarded::new("もう一度送るときに、操作IDを新しくする")
        .fault(
            &["起票、もう一度"],
            new("起票の操作IDを作り直す", "wmh", "task add"),
        )
        .fault(
            &["投入、もう一度"],
            new("投入の操作IDを作り直す", "kbp", "capture"),
        )
        .falls(CHECKS[1], json!(["ok", false]))
        .falls(CHECKS[3], json!(["ok", false]))
        .falls(CHECKS[4], json!([TASK, TASK]))
        .falls(CHECKS[5], json!([ENTRY, ENTRY]));
    Scenario::draft("S10-busy", &["IGK-3"], title)
        .uses(&["wmh", "kbp"])
        .fault(
            &["起票、鍵が空いた後"],
            lost("起票の返事を捨てる", "wmh", "task add"),
        )
        .fault(
            &["投入、鍵が空いた後"],
            lost("投入の返事を捨てる", "kbp", "capture"),
        )
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(|t| {
            let stage = Stage::new(t, true)?;
            let Stage { person, agent, .. } = &stage;
            let since = person.position("初めの位置")?;
            let actors = actors(person)?;
            let task = json!({"title": TASK, "purpose": "架空の目的"});
            let sent: [(_, _, &[&str], Value); 2] = [
                ("起票", "wmh", &["task", "add"], task),
                ("投入", "kbp", &["capture"], json!({ "body": ENTRY })),
            ];
            for ((what, product, words, input), checks) in sent.iter().zip(CHECKS.chunks(2)) {
                let op = t.id();
                let send = |when: &str| {
                    let ask = agent.ask(product, &format!("{what}、{when}"), words);
                    ask.op(&op).input(input.clone()).run()
                };
                let held = t.hold(product)?;
                let refused = send("鍵が空かない間")?;
                held.unlock().map_err(|e| format!("鍵を放せない: {e}"))?;
                t.check(checks[0], &refused, told(&refused), "busy");
                let saved = made(&send("鍵が空いた後")?.real_reply()?);
                let again = send("もう一度")?;
                let same = made(&again.reply()?) == saved;
                t.check(
                    checks[1],
                    &again,
                    json!([told(&again), same]),
                    json!(["ok", true]),
                );
            }
            let log = person.log("残ったもの", &since, &actors)?;
            let titles = log.things.values().map(|task| task["title"].clone());
            t.check(
                CHECKS[4],
                &log.call,
                titles.collect::<Value>(),
                json!([TASK]),
            );
            let entries = person.entries("残った投入", &agent.source())?;
            t.check(CHECKS[5], &entries.links, bodies(&entries), json!([ENTRY]));
            Step::Ok(())
        })
}
