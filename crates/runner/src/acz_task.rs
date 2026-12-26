//! ACZをWMHとKBPにつないで、WMHのTaskを付けて依頼するシナリオ。
//!
//! 期待の値は、約束の4章と `ACZ-IO.md`、ACZの `docs/DETAIL.md` の5章、8章、11章から書く。
//! 目印は、甲がTaskの題、乙が目的、丙が条件。

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::actor::{list, refs};
use crate::acz_held::{message, ran_with};
use crate::acz_linked::{actor, link, timed};
use crate::desk::{Desk, Talk, fine};
use crate::fake;
use crate::letters::{acz, launch, turn};
use crate::place::Place;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::first;
use crate::trial::{Step, Trial};

pub(crate) fn all() -> Vec<Scenario> {
    vec![requested()]
}

const CHECKS: [&str; 3] = [
    "Bのプロバイダに届いた、Taskの題、目的、条件の回数",
    "WMHの報告とKBPの投入の発端",
    "実行と投入の数",
];
const TASK: &str = "Taskを起票する";

/// エージェントの `wmh` か `kbp`。答えは、JSONで受け取る。
fn cli(product: &str, words: &[&str]) -> Value {
    let mut argv = vec![product];
    argv.extend(words);
    argv.push("--json");
    json!({"do": "run", "argv": argv})
}

/// 偽のプロバイダの入力の文に、目印が出た回数。文そのものは、知識が間に合ったかで変わるので、残さない。
fn counted(place: &Place, folder: &str) -> Step<Value> {
    let mut found: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let inputs = fake::by_provider(place, folder)?;
    for (provider, texts) in inputs.as_object().into_iter().flatten() {
        let marks = found.entry(provider.clone()).or_default();
        for text in list(texts).filter_map(Value::as_str) {
            for rest in text.split("目印").skip(1) {
                *marks.entry(rest.chars().take(1).collect()).or_default() += 1;
            }
        }
    }
    Ok(json!(found))
}

/// `acz:thread/<番号>#turn=n` を、会話の名前と番の形にする。ほかのものは、そのまま。
fn sourced(source: &Value, talks: &[(&str, &Talk)]) -> Value {
    let named = |(name, talk): &(&str, &Talk)| {
        let head = format!("acz:thread/{}#turn=", talk.id());
        let turn = source.as_str()?.strip_prefix(&head)?;
        Some(json!(format!("{name}#{turn}")))
    };
    talks.iter().find_map(named).unwrap_or(source.clone())
}

fn requested() -> Scenario {
    let title =
        "Taskを付けて依頼すると、受け手にTaskが1回届き、報告と投入の発端が受け手の応答を指す";
    let drop = |product: &str, name: &str, env: &str, op: &str| {
        json!({"name": name, "product": product, "op": op, "do": "rewrite_call",
               "env": {"remove": [env]}})
    };
    // エージェントの `acz` は中継役を通らないので、依頼は変えず、ACZがWMHから読むTaskの文を替える。
    let other = json!({"name": "Taskの文を替える", "product": "wmh", "op": "brief", "do": "rewrite_reply",
        "times": "all", "set": {"$.data.sections.title.text": "架空の別の題",
            "$.data.sections.purpose.text": "架空の別の目的",
            "$.data.sections.conditions.items[*].text": "架空の別の条件"}});
    let unguarded = Unguarded::new("ACZが読むTaskの文を替え、Bの呼び出しから発端を外す")
        .fault(&[BY_PRODUCT], other)
        .fault(
            &[BY_PRODUCT],
            drop("wmh", "報告の発端を外す", "WMH_SOURCE", "run report"),
        )
        .fault(
            &[BY_PRODUCT],
            drop("kbp", "投入の発端を外す", "KBP_SOURCE", "capture"),
        )
        // 守りを外す前の比べ方に、進行役の呼び出しが1つ要る。
        .fault(
            &[TASK],
            json!({"name": "起票を1ミリ秒待たせる", "product": "wmh", "op": "task add",
                   "do": "delay", "when": "call", "ms": 1}),
        )
        .falls(CHECKS[0], json!([0, 0, 0]))
        .falls(CHECKS[1], json!([null, null]));
    timed(Scenario::draft("S1-acz-task", &["IGK-1", "IGK-2"], title))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(flow)
}

fn flow(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    let op = t.id();
    let request = acz(&[
        "send",
        "--to",
        "<to-b",
        "--kind",
        "request",
        "--task",
        "<task",
        "--body",
        "架空の補足",
        "--op",
        &op,
    ]);
    let (accept, result) = (t.id(), t.id());
    let work = [
        json!({"do": "wait", "file": "msg"}),
        acz(&["reply", "<msg", "--as", "accept", "--op", &accept]),
        cli("wmh", &["task", "take", "<task"]),
        cli("wmh", &["run", "start", "<task"]),
        cli("wmh", &["run", "report", "<task", "--input", "report.json"]),
        cli("kbp", &["capture", "--input", "capture.json"]),
        acz(&[
            "reply",
            "<msg",
            "--as",
            "result",
            "--body",
            "架空の結果",
            "--op",
            &result,
        ]),
    ];
    // 依頼は、同じ作業場所の会話にしか送れない。起動の順は、B、A。
    let script = [
        launch(1, &[turn(&[]), turn(&work)]),
        launch(2, &[turn(&[request])]),
    ];
    let b = desk.talk("会話", "codex", &script.concat())?;
    let talk = |label: &str, talk: &Talk, text: &str| -> Step<()> {
        fine(&desk.send(label, talk, &t.id(), text)?).map(drop)
    };
    desk.say("Bを始める", &b, "架空の始め", || Ok(true))?;
    desk.ended("Bの始めの応答が終わる", &b)?;

    let who = actor(&desk, "Bの担当", &b)?;
    let input = json!({"title": "架空の写真整理 目印甲", "purpose": "架空の目的 目印乙",
        "conditions": ["架空の条件 目印丙"], "scope": "架空の写真整理の範囲",
        "requester": stage.admin, "assignee": who, "ready": true});
    let add = stage.person.ask("wmh", TASK, &["task", "add"]);
    let task = first(&stage.change(add.input(input))?, "task")?;
    let a = desk.beside("Aの会話を作る", &b, "claude", None)?;
    let report =
        json!({"result": "succeeded", "summary": "架空の報告の要約", "body": "架空の報告の本文"});
    for (name, text) in [
        ("task", task.clone()),
        ("to-b", b.id().to_owned()),
        ("report.json", report.to_string()),
        ("capture.json", json!({"body": "架空の気づき"}).to_string()),
    ] {
        t.plant(&format!("work/会話/{name}"), &text)?;
    }
    talk("Aに頼む", &a, "架空の頼み")?;
    let sent = ran_with(&desk, "Aの依頼の返事", &a, "架空の補足")?;
    t.plant("work/会話/msg", &message(&sent)?)?;
    ran_with(&desk, "Bが返す", &b, "架空の結果")?;
    desk.ended("Bの依頼の応答が終わる", &b)?;
    // Taskが2回渡っていないかは、この入力が届いた後で数える。
    desk.say("Bに様子を聞く", &b, "架空の様子", || Ok(true))?;
    desk.ended("Bの後の応答が終わる", &b)?;
    judge(t, &desk, &stage, &task, [("A", &a), ("B", &b)])
}

fn judge(t: &Trial, desk: &Desk, stage: &Stage, task: &str, talks: [(&str, &Talk); 2]) -> Step<()> {
    let found = desk.fake("Bに届いた回数", talks[1].1, counted, |_| true)?;
    let codex = &found.reply()?["codex"];
    let times: Vec<u64> = ["甲", "乙", "丙"]
        .iter()
        .map(|mark| codex[*mark].as_u64().unwrap_or(0))
        .collect();
    t.check(CHECKS[0], &found, json!(times), json!([1, 1, 1]));

    let person = &stage.person;
    let show = |product, label: &str, on: &str| {
        let call = person.ask(product, label, &["show", on]).run()?;
        Step::Ok(call.succeeded()?.whole()?["data"]["items"][0]["detail"].clone())
    };
    let done = show("wmh", "Taskを開く", task)?;
    let runs = done["runs"].as_array().map_or(0, Vec::len);
    let report = done["report_in_review"]
        .as_str()
        .ok_or("受入を待つ報告がない")?;
    let report = show("wmh", "報告を開く", report)?;
    let entries = refs(&person.export("kbp", "投入の書き出し")?, "kbp:entry/");
    let asked: Vec<&String> = entries.iter().collect();
    let entries = person.opened("kbp", "投入を開く", "show", &asked)?;
    let entries: Vec<&Value> = entries.iter().filter(|one| one["status"] == "ok").collect();
    let sources = [&report["source"]]
        .into_iter()
        .chain(entries.iter().map(|one| &one["detail"]["source"]))
        .map(|source| sourced(source, &talks));
    let sources: Vec<Value> = sources.collect();
    let last = desk.marks("目印の届いた先", talks[1].1)?;
    t.check(CHECKS[1], &last, json!(sources), json!(["B#2", "B#2"]));
    t.check(
        CHECKS[2],
        &last,
        json!([runs, entries.len()]),
        json!([1, 1]),
    );
    Ok(())
}
