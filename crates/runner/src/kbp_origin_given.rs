//! 発端を `--source` で別に指して書いたものも、書いた会話が後から `codex` に送れなくなれば出ないこと。
//! 台帳の資料は、利用者が改訂しても、前の版を書いた会話を引き継ぐこと（IGK-5）。
//!
//! 期待の値は、約束の4章「後から `deny` に変わったとき」と、KBPの `docs/detail.md` の「発端の引き継ぎ」
//! （`--source` を渡しても `KBP_SOURCE` のTurnは結び、返す発端は渡したものだけ）と「道具とスキル」（新しい版は、
//! 前の版を元としてつなぐ）から書く。
//!
//! 守りを外すと、エージェントの `kbp` から、発端（`KBP_SOURCE`）を落とす。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::value;
use crate::acz_linked::{actor, link};
use crate::acz_origin::unhurried;
use crate::adoption::DRAFT;
use crate::desk::fine;
use crate::kbp_reading::{Items, Outside, delivering, expected, item, patient, replied, run};
use crate::letters::{launch, turn};
use crate::plan::{Allowed, BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{first, proposing, sourcing};
use crate::trial::{Step, Trial};

const BEFORE: &str = "送れなくする前は、書いたものがcodexに全部出る";
const TIGHTENED: &str =
    "書いた会話を送れなくすると、指した発端のものも、改訂した資料も、codexに出ない";
const SOURCE: &str = "送れなくした後のchangesとshowは、--sourceで渡した発端を返す";

/// エージェントが書く。初めの3つは、発端に作業を指す。最後の資料は、指さずに書き、後で利用者が改訂する。
fn writes() -> Vec<Value> {
    let given = ["--source", "<task"];
    let with = |words: &[&str], file: &str| run(&[words, &given, &["--input", file]].concat());
    vec![
        with(&["kbp", "capture"], "agent-g-capture.json"),
        run(&[
            &["kbp", "proposal", "add"],
            &given[..],
            &["--file", "agent-g.md"],
        ]
        .concat()),
        with(&["kbp", "source", "add"], "agent-g-source.json"),
        run(&["kbp", "source", "add", "--input", "agent-old-source.json"]),
    ]
}

fn source(mark: &str) -> Value {
    json!({"class": "paper", "title": format!("架空の資料{mark} 目印"),
           "summary": "架空の要点", "place": "架空の棚"})
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let ask = stage
        .person
        .ask("wmh", "発端の作業を作る", &["task", "add"]);
    let input = json!({"title": "架空の発端", "purpose": "架空の目的"});
    let task = first(&stage.change(ask.input(input))?, "task")?;
    let listed = stage.person.ask("wmh", "担当の一覧", &["actor", "list"]);
    let listed = listed.run()?.reply()?;
    let automation = list(&listed["data"]["items"])
        .find(|one| one["title"] == "KBPの自動処理")
        .and_then(|one| one["ref"].as_str())
        .ok_or_else(|| format!("自動処理の担当がない: {listed}"))?
        .to_owned();
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    patient(t, "")?;
    unhurried(t, &desk)?;
    let a = desk.talk("会話", "claude", &launch(1, &[turn(&writes())]))?;
    actor(&desk, "Aの担当", &a)?;
    let plant = |name: &str, text: &str| t.plant(&format!("work/会話/{name}"), text);
    plant("task", &task)?;
    let body = json!({"body": "架空の投入甲 目印"});
    plant("agent-g-capture.json", &body.to_string())?;
    let draft = DRAFT.replace("topics: [架空]", "topics: [家計]");
    plant("agent-g.md", &draft)?;
    plant("agent-g-source.json", &source("甲").to_string())?;
    plant("agent-old-source.json", &source("乙").to_string())?;
    fine(&desk.send("架空の依頼", &a, &t.id(), "架空の依頼")?)?;
    desk.ended("応答の終わり", &a)?;

    let made = |word: &str| -> Step<(String, String)> { Ok(item(&replied(t, "会話", word)?)) };
    let proposal = made("agent-g.md")?;
    let entry = made("agent-g-capture")?.0;
    let given = made("agent-g-source")?.0;
    let old = replied(t, "会話", "agent-old-source")?;
    let old_at = old["data"]["items"][0]["ref"].as_str();
    let old_at = old_at.ok_or("改訂する資料がない")?.to_owned();
    let words = ["source", "version", old_at.as_str()];
    let ask = stage.person.ask("kbp", "台帳の資料を改める", &words);
    stage.change(ask.input(source("丙")))?;
    let known = stage.accepted("知識を採用する", &proposal)?;
    let ask = stage.person.ask("kbp", "人の投入", &["capture"]);
    let mine = stage.change(ask.input(json!({"body": "架空の投入丁 目印"})))?;
    let items: Items = vec![
        ("指した投入", entry.clone()),
        ("指した知識", known),
        ("指した資料", given.clone()),
        ("改めた資料", item(&old).0),
        ("人の投入", item(&mine).0),
    ];
    let names: Vec<&str> = items.iter().map(|(name, _)| *name).collect();

    let outside = Outside { stage: &stage };
    let position = outside.changes(&automation, "初めの位置", None)?.reply()?;
    let position = position["data"]["position"].as_str();
    let position = position.ok_or("changesの位置がない")?;
    let (generation, _) = position.split_once(':').ok_or("位置を読めない")?;
    let (call, seen) = outside.look("前", &items)?;
    t.check(BEFORE, &call, seen, expected(&names, ""));

    let deny = json!({"all": "allow", "except": {"codex": "deny"}});
    value(t, &desk, "Aを送れなくする", &a, deny)?;
    let (call, seen) = outside.look("後", &items)?;
    t.check(TIGHTENED, &call, seen, expected(&names, "指改"));

    let start = format!("{generation}:0");
    let call = outside.changes(&automation, "後のchanges", Some(&start))?;
    let reply = call.reply()?;
    let shown = stage
        .person
        .ask("kbp", "投入を開く", &["show", entry.as_str()]);
    let shown = shown.run()?.reply()?["data"]["items"][0]["detail"]["source"].clone();
    let shown = if shown == task.as_str() {
        json!("渡した作業")
    } else {
        shown
    };
    let named = [("投入", entry), ("案", proposal.0), ("資料", given)];
    let mut returned: Vec<Value> = named
        .iter()
        .map(|(name, on)| {
            let mut sources: Vec<Value> = list(&reply["data"]["items"])
                .filter(|one| one["ref"].as_str().is_some_and(|at| at.starts_with(on)))
                .map(|one| match one["source"].as_str() {
                    Some(at) if at == task => json!("渡した作業"),
                    _ => one["source"].clone(),
                })
                .collect();
            sources.dedup();
            json!([name, sources])
        })
        .collect();
    returned.push(json!(["投入のshow", shown]));
    t.check(SOURCE, &call, json!(returned), sourced(true));
    Ok(())
}

/// `linked` でなければ、投入と資料は、変化がないので `changes` に出ない。
fn sourced(linked: bool) -> Value {
    let given = json!(["渡した作業"]);
    let other = if linked { given.clone() } else { json!([]) };
    json!([
        ["投入", other],
        ["案", given],
        ["資料", other],
        ["投入のshow", "渡した作業"]
    ])
}

pub fn scenario() -> Scenario {
    let all = [
        "指した投入",
        "指した知識",
        "指した資料",
        "改めた資料",
        "人の投入",
    ];
    let unguarded = Unguarded::new("エージェントのkbpから、発端（KBP_SOURCE）を落とす")
        .fault(
            &[BY_PRODUCT],
            json!({"name": "発端を落とす", "product": "kbp", "contains": "agent-",
                   "do": "rewrite_call", "times": "all", "env": {"remove": ["KBP_SOURCE"]}}),
        )
        // 守りを外す前の比べ方に、進行役の呼び出しが1つ要る。
        .fault(
            &["WMHを作る"],
            json!({"name": "作るのを1ミリ秒待たせる", "product": "wmh", "op": "init",
                   "do": "delay", "when": "call", "ms": 1}),
        )
        .falls(TIGHTENED, expected(&all, ""))
        .falls(SOURCE, sourced(false));
    let title =
        "発端を別に指して書いたものと、改訂した台帳の資料も、書いた会話が送れなくなれば出ない";
    let draft = Scenario::draft("S5-kbp-origin-given", &["IGK-5"], title);
    // エージェントの変更案が1つと、資料が2つ。
    let written = Allowed {
        count: 3,
        ..proposing(BY_PRODUCT)
    };
    delivering(draft)
        .allow(written)
        .allow(sourcing("台帳の資料を改める"))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&[BEFORE, TIGHTENED, SOURCE])
        .unguarded(unguarded)
        .steps(steps)
}
