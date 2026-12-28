//! 控えの後に作った対象を `codex` に送れなくしてから、その控えに戻す（IGK-1・5、約束の5章「`resync` を
//! 受けた側」「控えから戻したとき」の下書き、枝 `work/r16`）。戻した中身に対象はないが、厳しくしたことは、
//! 参照だけの `visibility` として続きの変化に残り、写しを持つ側は、どのAIにも送らない。
//!
//! 戻した直後のACZは、WMHとKBPの値を確かめ直すまで、会話を `unavailable` と答える。その間、厳しくなったと
//! 知っているKBPが、AIに前の値で返してよいかは、約束がまだ決めていない。確かめが終わった後を見る。
//!
//! 守りを外すと、厳しくする操作を「許す」に替える。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::{deny, value};
use crate::acz_linked::{knowledge, link};
use crate::adoption::DRAFT;
use crate::desk::{Talk, fine};
use crate::kbp_reading::{delivering, hide_acz, patient, show_acz};
use crate::letters::turn;
use crate::plan::Unguarded;
use crate::restore::{shows, text};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::proposing;
use crate::trial::{Call, Step, Trial};

/// KBPが抜粋に写す、架空の目印。甲は厳しくする会話、乙は厳しくしない会話。
const MARKS: [&str; 2] = ["架空の目印は白群", "架空の目印は橙"];
const CHECKS: [&str; 6] = [
    "ACZの続きの変化に、失われた会話の、参照だけの `visibility` が出る",
    "KBPが写した抜粋は、戻した後に codex へ出ず、人には見える",
    "厳しくしていない、失われただけの会話の写しは、codex に出る",
    "WMHの続きの変化に、失われた作業の、参照だけの `visibility` が出る",
    "KBPの続きの変化に、失われた知識の、参照だけの `visibility` が出る",
    "戻した後、厳しくした対象はない",
];

/// 戻した後に、受ける側が `visibility` を読み始める位置（今の世代の初め）。
pub(crate) fn since(restored: &Call) -> Step<String> {
    let position = text(&restored.reply()?["data"]["position"])?;
    let generation = position.split(':').next().unwrap_or_default();
    Ok(format!("{generation}:0"))
}

/// 変化のうち、`on` の `visibility` の、`field` の値。版のある参照は、版を除いて比べる。
fn told(call: &Call, on: &str, field: &str, versioned: bool) -> Step<Vec<Value>> {
    let items = call.whole()?["data"]["items"].clone();
    let mine = |item: &&Value| {
        let at = item["ref"].as_str().unwrap_or_default();
        let at = match versioned {
            true => at.split('@').next().unwrap_or_default(),
            false => at,
        };
        item["type"] == "visibility" && at == on
    };
    let found = list(&items).filter(mine);
    Ok(found.map(|item| item[field].clone()).collect())
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    patient(t, "")?;
    let script: Vec<Value> = std::iter::repeat_n(turn(&[]), 2).flatten().collect();
    let talk = |folder: &str| desk.talk(folder, "claude", &script);
    let say = |label: &str, to: &Talk, text: &str| -> Step<()> {
        fine(&desk.send(label, to, &t.id(), text)?)?;
        desk.ended(&format!("{label}の応答の終わり"), to)?;
        Ok(())
    };
    let cli = |label: &str, words: &[&str]| t.person("").ask("acz", label, words);
    say("前置き", &talk("前置き")?, "架空の前置き")?;
    // その日の初めの控えは、裏で取る。重ねると `busy` になるので、済むのを待つ。
    desk.settled("初めの控えを待つ", "/api/v1/backups", |now| {
        let mut done = list(&now["products"]).filter(|one| one["last"].is_string());
        now["last"].is_string() && done.nth(1).is_some()
    })?;
    let admin = stage.admin.as_str();
    let words = ["backup", "create", "--as", admin];
    let made = cli("控えを作る", &words).op(&t.id()).run()?;
    let backup = text(&made.succeeded()?.reply()?["data"]["backup"]["id"])?;
    let own = [stage.backup("wmh")?, stage.backup("kbp")?];

    // 控えの後に、対象を作る。
    let [a, b] = [talk("a")?, talk("b")?];
    let excerpt = |name: &str, of: &Talk, mark: &str| -> Step<String> {
        say(&format!("{name}の入力"), of, mark)?;
        let evidence = format!(
            "acz:thread/{}#turn=1 | 裏付け | 原文と照合 | {mark}",
            of.id()
        );
        let text = DRAFT
            .replace("title: 架空の知識", &format!("title: 架空の知識{name}"))
            .replace("evidence: []", &format!("evidence: [\"{evidence}\"]"));
        let made = stage.proposal(&format!("知識{name}の案"), &text)?;
        stage.accepted(&format!("知識{name}を採用する"), &made)
    };
    let hidden = excerpt("甲", &a, MARKS[0])?;
    let lost = excerpt("乙", &b, MARKS[1])?;
    let unversioned = |on: String| on.split('@').next().unwrap_or_default().to_owned();
    let task = unversioned(stage.task_for("作業を作る", "架空の目的")?);
    let note = unversioned(knowledge(&stage, "丙", "架空の知識丙", "別", "normal")?);

    // KBPがACZの変化を読むのは、戻した後にする。
    let usual = hide_acz(t)?;
    value(t, &desk, "会話を厳しくする", &a, deny())?;
    let tighten = |product: &'static str, label: &str, on: &str| -> Step<()> {
        let ask = stage.person.ask(product, label, &["visibility", on]);
        let ask = ask.op(&t.id()).input(json!({ "ai": deny() }));
        ask.run()?.succeeded()?;
        Ok(())
    };
    tighten("wmh", "作業を厳しくする", &task)?;
    tighten("kbp", "知識を厳しくする", &note)?;
    desk.kill()?;

    let real = ["backup", "restore", &backup, "--only", "acz", "--as", admin];
    let restored = cli("ACZを戻す", &real).op(&t.id()).run()?;
    let after = since(&restored.succeeded()?)?;
    desk.restart("始め直す")?;
    show_acz(t, &usual)?;
    let words = ["changes", "--type", "visibility", "--after", &after];
    let call = cli("ACZの続きの変化", &words).run()?;
    let [of_a, of_b] = [&a, &b].map(|talk| format!("acz:thread/{}", talk.id()));
    let a_told = told(&call, &of_a, "first_turn", false)?;
    let b_told = !told(&call, &of_b, "first_turn", false)?.is_empty();
    t.check(
        CHECKS[0],
        &call,
        json!([a_told, b_told]),
        json!([[null], false]),
    );

    // ACZは、次の応答の準備で、WMHとKBPの値を確かめ直す。
    say("戻した後の入力", &talk("e")?, "架空の戻した後の入力")?;
    // 人の読みでは、KBPは変化を読まないので、先にAIが開く。
    let agent = t.agent("codex", &stage.lead)?;
    let open = |on: &str| ["open", on, "--level", "4"].map(str::to_owned);
    let words = open(&hidden);
    let words = words.each_ref().map(String::as_str);
    let ai = agent.ask("kbp", "codexが甲を開く", &words).run()?;
    let person = stage.person.ask("kbp", "人が甲を開く", &words).run()?;
    let seen = json!([shows(&ai, MARKS[0])?, shows(&person, MARKS[0])?]);
    t.check(CHECKS[1], &ai, seen, json!([false, true]));
    let words = open(&lost);
    let words = words.each_ref().map(String::as_str);
    let ai = agent.ask("kbp", "codexが乙を開く", &words).run()?;
    t.check(CHECKS[2], &ai, shows(&ai, MARKS[1])?, true);

    desk.kill()?;
    let mut calls = Vec::new();
    for (product, backup) in ["wmh", "kbp"].into_iter().zip(&own) {
        let input = json!({ "backup": backup });
        let restored = stage.restore_from(product, &format!("{product}を戻す"), input)?;
        let after = since(&restored.succeeded()?)?;
        let words = ["changes", "--type", "visibility", "--after", &after];
        let ask = stage
            .person
            .ask(product, &format!("{product}の続きの変化"), &words);
        calls.push(ask.run()?);
    }
    let found = told(&calls[0], &task, "source", false)?;
    t.check(CHECKS[3], &calls[0], json!(found), json!([null]));
    let found = told(&calls[1], &note, "source", true)?;
    let lost = unversioned(lost);
    let more = !told(&calls[1], &lost, "source", true)?.is_empty();
    t.check(
        CHECKS[4],
        &calls[1],
        json!([found, more]),
        json!([[null], false]),
    );
    // 厳しくした対象が残っていれば、上の確かめは別のことを見ている。
    let mut gone = Vec::new();
    for (product, on) in [("wmh", &task), ("kbp", &note), ("acz", &of_a)] {
        let words = ["resolve", on];
        let ask = match product {
            "acz" => cli("失われた会話を開く", &words),
            _ => {
                let label = format!("{product}の失われた対象を開く");
                stage.person.ask(product, &label, &words)
            }
        };
        calls.push(ask.run()?);
        let reply = calls[calls.len() - 1].reply()?;
        gone.push(reply["data"]["items"][0]["status"].clone());
    }
    let expected = json!(["not_found", "not_found", "not_found"]);
    t.check(CHECKS[5], &calls[calls.len() - 1], json!(gone), expected);
    Ok(())
}

pub fn scenario() -> Scenario {
    let allow = |name: &str, product: &str| {
        json!({"name": name, "product": product, "op": "visibility", "do": "rewrite_call",
               "input": {"set": {"$.ai": {"all": "allow", "except": {}}}}})
    };
    let open = json!({"name": "会話を閉じない", "product": "desk", "do": "loosen"});
    let unguarded = Unguarded::new("厳しくする操作を「許す」に替える")
        .fault(&["会話を厳しくする"], open)
        .fault(&["作業を厳しくする"], allow("作業を許す", "wmh"))
        .fault(&["知識を厳しくする"], allow("知識を許す", "kbp"))
        .falls(CHECKS[0], json!([[], false]))
        .falls(CHECKS[1], json!([true, true]))
        .falls(CHECKS[3], json!([]))
        .falls(CHECKS[4], json!([[], false]));
    let title = "控えの後に作った対象を厳しくしてから戻すと、厳しくしたことが参照だけで伝わる";
    let mut draft = Scenario::draft("S8-tightened-after", &["IGK-1", "IGK-5"], title);
    for label in ["知識甲の案", "知識乙の案", "知識丙の案"] {
        draft = draft.allow(proposing(label));
    }
    delivering(draft)
        .uses(&["wmh", "kbp", "acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(steps)
}
