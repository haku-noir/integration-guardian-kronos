//! エージェントが書いたものは、発端の会話が後から `codex` に送れなくなると、KBPでも送れなくなること（IGK-5）。
//!
//! 期待の値は、約束の4章「後から `deny` に変わったとき」と5章、KBPの `docs/detail.md` の「発端の引き継ぎ」
//! から書く。読んだ文書が後から厳しくなった分（元に挙げ忘れた形）は、約束の4章の限界で、ACZがWMHを
//! 読み直すまでは合否にしない。ACZから後で始めた `codex` の会話と、その後の端末の `codex` で、ACZが準備の
//! 待ちの中でWMHを読み終えた場合を見る。
//!
//! 守りを外すと、エージェントの `kbp` から、発端（`KBP_SOURCE`）を落とす。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::value;
use crate::acz_linked::{actor, link, roomy, told};
use crate::adoption::DRAFT;
use crate::desk::{Desk, Talk, fine};
use crate::fake;
use crate::kbp_reading::{
    Items, MATCH, Outside, WORDS, delivering, expected, item, patient, replied, row, run,
};
use crate::letters::{launch, turn};
use crate::plan::{Allowed, BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{first, proposing};
use crate::trial::{Step, Trial};

const BEFORE: &str = "厳しくする前は、書いたものがcodexに全部出る";
const TIGHTENED: &str = "Aを送れなくした次の読みから、Aが書いたものと知識が、codexに出ない";
const CHANGES: &str = "changesに、Aが書いたもののvisibilityが出る";
const SOURCE: &str = "厳しくする前のchangesは、Aの変更案の発端に、AのTurnを返す";
const LOOSENED: &str = "Aを緩めても、KBPの値は戻らない";
const NEW_TALK: &str =
    "文書を厳しくした後にACZから始めたcodexの会話に、読んだEが書いたものが出ない";
const TERMINAL: &str = "その後の端末のcodexにも、Eが書いたものが出ない";
const OF_E: [&str; 3] = ["E投入", "E知識", "E資料"];
/// エージェントが、投入、変更案、台帳の資料を書く。ファイル名の `agent-` で、守りを外す行が当たる。
fn writes(name: &str) -> Vec<Value> {
    let file = |end: &str| format!("agent-{name}{end}");
    vec![
        run(&["kbp", "capture", "--input", &file("-capture.json")]),
        run(&["kbp", "proposal", "add", "--file", &file(".md")]),
        run(&["kbp", "source", "add", "--input", &file("-source.json")]),
    ]
}

fn planted(t: &Trial, name: &str, mark: &str) -> Step<()> {
    let to = |end: &str, text: &str| t.plant(&format!("work/会話/agent-{name}{end}"), text);
    let body = json!({"body": format!("架空の投入{mark} 目印")});
    to("-capture.json", &body.to_string())?;
    let source = json!({"class": "paper", "title": format!("架空の資料{mark} 目印"),
                        "summary": "架空の要点", "place": "架空の棚"});
    to("-source.json", &source.to_string())?;
    to(".md", &draft(mark))?;
    Ok(())
}

fn draft(mark: &str) -> String {
    DRAFT
        .replace("title: 架空の知識", &format!("title: 架空の知識{mark}"))
        .replace("topics: [架空]", "topics: [家計]")
}

/// ACZから始めた `codex` の会話が、Eの書いたものを読む。
fn reading(items: &Items) -> Vec<Value> {
    let on = |name: &str| {
        let found = items.iter().find(|(known, _)| *known == name);
        found.map_or("", |(_, on)| on.as_str())
    };
    vec![
        run(&["kbp", "show", on("E知識")]),
        run(&["kbp", "open", on("E知識"), "--level", "1"]),
        run(&["kbp", "match", "--input", "match.json"]),
        run(&["kbp", "search", WORDS[0]]),
        run(&["kbp", "search", WORDS[1]]),
        run(&["kbp", "show", on("E投入")]),
        run(&["kbp", "show", on("E資料")]),
    ]
}

/// 最後の応答が読んだ値。
fn read_last(t: &Trial, items: &Items) -> Step<Value> {
    let done = fake::commands(t.place, "会話")?;
    let replies: Vec<&Value> = list(&done).map(|row| &row["reply"]).collect();
    let Some([show, opened, matched, marks, knowledge, entry, source]) =
        replies.last_chunk::<7>().copied()
    else {
        return Err(format!("codexの会話のコマンドが足りない: {done}"));
    };
    let of = |name: &str, replies: [&Value; 3], opened| {
        let found = items.iter().find(|(known, _)| *known == name);
        row(
            name,
            found.map_or("", |(_, on)| on.as_str()),
            replies,
            opened,
        )
    };
    Ok(json!([
        of(OF_E[0], [entry, matched, marks], None),
        of(OF_E[1], [show, matched, knowledge], Some(opened)),
        of(OF_E[2], [source, matched, marks], None),
    ]))
}

/// ACZの準備の待ち（`prepare_wait_seconds`、初めは2秒）を延ばして、始め直す。混んだPCで、WMHを読み
/// 終える前に待ちが過ぎないようにする（KBPの待ちを延ばすのと同じ）。
pub(crate) fn unhurried(t: &Trial, desk: &Desk) -> Step<()> {
    let path = t.place.dir.join("config/acz.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let text = format!("{text}[intervals]\nprepare_wait_seconds = 30\n");
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    desk.kill()?;
    desk.restart("待ちを延ばして始め直す")?;
    Ok(())
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let ask = stage.person.ask("wmh", "文書を置く", &["doc", "add"]);
    let input = json!({"title": "架空の文書", "body": "架空の本文", "state": "current"});
    let doc = first(&stage.change(ask.input(input))?, "doc")?;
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
    // Aの2回目の応答は、利用者が書いた案を、代わりに採用する。
    let proxy = run(&[
        "kbp",
        "proposal",
        "accept",
        "<h",
        "--expect",
        "<hrev",
        "--decided-by",
        "<admin",
        "--input",
        "empty.json",
    ]);
    let mut reads = vec![run(&["wmh", "show", "<doc"])];
    reads.extend(writes("e"));
    let script = [
        launch(1, &[turn(&writes("a")), turn(&[proxy])]),
        launch(2, &[turn(&reads)]),
    ]
    .concat();
    let a = desk.talk("会話", "claude", &script)?;
    let e = desk.beside("Eの会話を作る", &a, "claude", None)?;
    actor(&desk, "Aの担当", &a)?;
    actor(&desk, "Eの担当", &e)?;
    planted(t, "a", "甲")?;
    planted(t, "e", "乙")?;
    t.plant("work/会話/doc", &doc)?;
    t.plant("work/会話/empty.json", "{}")?;
    t.plant(
        "work/会話/match.json",
        &json!({ "title": MATCH }).to_string(),
    )?;
    let say = |talk: &Talk, text: &str| -> Step<()> {
        fine(&desk.send(text, talk, &t.id(), text)?)?;
        desk.ended(&format!("{text}の応答の終わり"), talk)?;
        Ok(())
    };
    say(&a, "架空のAの一")?;
    say(&e, "架空のEの一")?;

    let mut items = Items::new();
    let mut proposed = String::new();
    for (name, [entry, known, source]) in [
        ("a", ["A投入", "A知識", "A資料"]),
        ("e", ["E投入", "E知識", "E資料"]),
    ] {
        let made = item(&replied(t, "会話", &format!("agent-{name}.md"))?);
        if name == "a" {
            proposed = made.0.clone();
        }
        let on = item(&replied(t, "会話", &format!("agent-{name}-capture"))?).0;
        items.push((entry, on));
        items.push((known, stage.accepted(&format!("{known}を採用する"), &made)?));
        let on = item(&replied(t, "会話", &format!("agent-{name}-source"))?).0;
        items.push((source, on));
    }
    // 利用者が本人として書く。発端は、AのTurn。
    let source = format!("acz:thread/{}#turn=1", a.id());
    let words = ["capture", "--source", source.as_str()];
    let ask = stage.person.ask("kbp", "人の投入", &words);
    let mine = stage.change(ask.input(json!({"body": "架空の投入丙 目印"})))?;
    items.push(("人の投入", item(&mine).0));
    let (h, rev) = stage.proposal("人の案", &draft("丁"))?;
    t.plant("work/会話/h", &format!("{h}@1"))?;
    t.plant("work/会話/hrev", &rev)?;
    t.plant("work/会話/admin", &stage.admin)?;
    say(&a, "架空のAの二")?;
    let accepted = replied(t, "会話", "accept")?;
    let known = list(&accepted["data"]["items"])
        .filter_map(|one| one["ref"].as_str())
        .find(|on| on.starts_with("kbp:knowledge/"))
        .ok_or_else(|| format!("代理の採用で知識ができていない: {accepted}"))?;
    let known = known.split('@').next().unwrap_or_default().to_owned();
    items.push(("代理採用の知識", known));
    let names: Vec<&str> = items.iter().map(|(name, _)| *name).collect();

    let outside = Outside { stage: &stage };
    let position = outside.changes(&automation, "初めの位置", None)?.reply()?;
    let position = position["data"]["position"].as_str();
    let position = position.ok_or("changesの位置がない")?.to_owned();
    let (call, seen) = outside.look("前", &items)?;
    t.check(BEFORE, &call, seen, expected(&names, ""));
    let (generation, _) = position.split_once(':').ok_or("位置を読めない")?;
    let start = format!("{generation}:0");
    let call = outside.changes(&automation, "厳しくする前のchanges", Some(&start))?;
    let turn_of_a = format!("acz:thread/{}#turn=1", a.id());
    let mut sources: Vec<Value> = list(&call.reply()?["data"]["items"])
        .filter(|one| {
            let on = one["ref"].as_str();
            on.is_some_and(|on| on.starts_with(proposed.as_str()))
        })
        .map(|one| match one["source"].as_str() {
            Some(at) if at == turn_of_a => json!("AのTurn"),
            _ => one["source"].clone(),
        })
        .collect();
    sources.dedup();
    t.check(SOURCE, &call, json!(sources), json!(["AのTurn"]));

    let deny = json!({"all": "allow", "except": {"codex": "deny"}});
    value(t, &desk, "Aを送れなくする", &a, deny.clone())?;
    let (call, seen) = outside.look("Aの後", &items)?;
    t.check(TIGHTENED, &call, seen, expected(&names, "A"));
    let call = outside.changes(&automation, "Aの後のchanges", Some(&position))?;
    let reply = call.reply()?;
    let entry = |on: &str, kind: &Value| {
        let named = items
            .iter()
            .find(|(_, known)| on.starts_with(known.as_str()));
        let name = match named {
            Some((name, _)) => *name,
            None if on.starts_with(proposed.as_str()) => "A案",
            None => "ほか",
        };
        json!([name, kind])
    };
    let mut told_of: Vec<Value> = list(&reply["data"]["items"])
        .map(|one| entry(one["ref"].as_str().unwrap_or_default(), &one["type"]))
        .collect();
    told_of.sort_by_key(Value::to_string);
    let mut all: Vec<Value> = ["A投入", "A知識", "A資料", "A案"]
        .map(|name| json!([name, "visibility"]))
        .into();
    all.sort_by_key(Value::to_string);
    t.check(CHANGES, &call, json!(told_of), json!(all));

    value(t, &desk, "Aを緩める", &a, json!({"all": "allow"}))?;
    let (call, seen) = outside.look("緩めた後", &items)?;
    t.check(LOOSENED, &call, seen, expected(&names, "A"));

    // ここから、ACZがWMHを読むきっかけは、新しい `codex` の会話の準備だけ。
    let ask = stage
        .person
        .ask("wmh", "文書を厳しくする", &["visibility", &doc]);
    stage.change(ask.input(json!({"ai": deny, "reason": "架空の訳"})))?;
    let turns = vec![turn(&reading(&items)); 3];
    fake::script(t.place, "会話", &[script, roomy(3, &turns)].concat())?;
    let c = desk.beside("codexの会話を作る", &a, "codex", None)?;
    actor(&desk, "codexの担当", &c)?;
    told(t, &desk, &c, "架空のcodexの依頼", false)?;
    let call = desk.ended("codexの応答の終わり", &c)?;
    let seen = read_last(t, &items)?;
    t.check(NEW_TALK, &call, seen, expected(&OF_E, "E"));
    let (call, seen) = outside.look("端末", &items)?;
    t.check(TERMINAL, &call, seen, expected(&names, "AE"));
    Ok(())
}

/// エージェントが書く呼び出しから、発端を落とす行。`proposal add` は約束の操作の一覧にないので、
/// 操作でなく、引数のファイル名で当てる。
fn unsourced() -> Value {
    json!({"name": "発端を落とす", "product": "kbp", "contains": "agent-", "do": "rewrite_call", "times": "all",
           "env": {"remove": ["KBP_SOURCE"]}})
}

pub fn scenario() -> Scenario {
    let all = [
        "A投入",
        "A知識",
        "A資料",
        "E投入",
        "E知識",
        "E資料",
        "人の投入",
        "代理採用の知識",
    ];
    let unguarded = Unguarded::new("エージェントのkbpから、発端（KBP_SOURCE）を落とす")
        .fault(&[BY_PRODUCT], unsourced())
        // 守りを外す前の比べ方に、進行役の呼び出しが1つ要る。
        .fault(
            &["WMHを作る"],
            json!({"name": "作るのを1ミリ秒待たせる", "product": "wmh", "op": "init",
                   "do": "delay", "when": "call", "ms": 1}),
        )
        .falls(TIGHTENED, expected(&all, ""))
        .falls(CHANGES, json!([]))
        .falls(SOURCE, json!([null]))
        .falls(LOOSENED, expected(&all, ""))
        .falls(NEW_TALK, expected(&OF_E, ""))
        .falls(TERMINAL, expected(&all, ""));
    let title = "発端の会話や、そこで読んだ文書が後から厳しくなると、エージェントが書いたものもcodexに出ない";
    let draft = Scenario::draft("S5-kbp-origin", &["IGK-5"], title);
    // エージェントの変更案と資料は、AとEで1つずつ。
    let written = Allowed {
        count: 4,
        ..proposing(BY_PRODUCT)
    };
    delivering(draft)
        .allow(written)
        .allow(proposing("人の案"))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&[
            BEFORE, SOURCE, TIGHTENED, CHANGES, LOOSENED, NEW_TALK, TERMINAL,
        ])
        .unguarded(unguarded)
        .steps(steps)
}
