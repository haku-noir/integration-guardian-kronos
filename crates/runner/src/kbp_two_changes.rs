//! 同じ会話の、違うTurnから始まる変化が二つたまった後も、`codex` が `kbp` を読めること（IGK-5）。
//!
//! 期待の値は、約束の4章（読んだものの不可は、その後の会話に付き、書いたものに伝わる）と、KBPの
//! `docs/detail.md` の「変化の読み方」から書く。1番のTurnで書いた投入をKBPに読ませてから、2番と3番の
//! Turnで、送れないAIのある文書を一つずつ読む。その間は、KBPからACZを隠して変化を読ませず、二つを
//! ためる。
//!
//! 守りを外すと、文書を厳しくしない。

use serde_json::{Value, json};

use crate::acz_linked::{actor, link};
use crate::desk::fine;
use crate::kbp_reading::{
    WORDS, delivering, hide_acz, item, patient, replied, run, show_acz, status,
};
use crate::letters::{launch, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::first;
use crate::trial::{Step, Trial};

const READ: &str = "codexのkbpは断られず、変化の前の投入が出て、後の投入は出ない";
const DOCS: [(&str, &str, &str); 2] = [
    ("一つ目の文書", "一つ目の文書を厳しくする", "agy"),
    ("二つ目の文書", "二つ目の文書を厳しくする", "codex"),
];

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let mut docs = Vec::new();
    for (name, tighten, denied) in DOCS {
        let ask = stage.person.ask("wmh", name, &["doc", "add"]);
        let input =
            json!({"title": format!("架空の{name}"), "body": "架空の本文", "state": "current"});
        let doc = first(&stage.change(ask.input(input))?, "doc")?;
        let ask = stage.person.ask("wmh", tighten, &["visibility", &doc]);
        let deny = json!({"all": "allow", "except": {denied: "deny"}});
        stage.change(ask.input(json!({"ai": deny, "reason": "架空の訳"})))?;
        docs.push(doc);
    }
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    patient(t, "")?;
    let write = |file: &str| run(&["kbp", "capture", "--input", file]);
    let read = |doc: &str| run(&["wmh", "show", doc]);
    let script = [
        turn(&[write("one.json")]),
        turn(&[read("<doc1")]),
        turn(&[read("<doc2"), write("three.json")]),
    ];
    let a = desk.talk("会話", "claude", &launch(1, &script))?;
    actor(&desk, "Aの担当", &a)?;
    let plant = |name: &str, text: &str| t.plant(&format!("work/会話/{name}"), text);
    plant("doc1", &docs[0])?;
    plant("doc2", &docs[1])?;
    for (name, mark) in [("one.json", "甲"), ("three.json", "丙")] {
        let body = json!({"body": format!("架空の投入{mark} 目印")});
        plant(name, &body.to_string())?;
    }
    let say = |text: &str| -> Step<()> {
        fine(&desk.send(text, &a, &t.id(), text)?)?;
        desk.ended(&format!("{text}の応答の終わり"), &a)?;
        Ok(())
    };
    say("架空の一")?;
    let one = item(&replied(t, "会話", "one.json")?).0;
    // 1番のTurnの値を、KBPに覚えさせる。
    let claude = t.agent("claude", &stage.lead)?;
    claude.ask("kbp", "claudeが読む", &["show", &one]).run()?;

    let usual = hide_acz(t)?;
    say("架空の二")?;
    say("架空の三")?;
    show_acz(t, &usual)?;
    let three = item(&replied(t, "会話", "three.json")?).0;

    let codex = t.agent("codex", &stage.lead)?;
    let ask = |label: &str, words: &[&str]| codex.ask("kbp", label, words).run();
    let searched = ask("codexの検索", &["search", WORDS[0]])?;
    let before = ask("codexの前の投入", &["show", &one])?;
    let after = ask("codexの後の投入", &["show", &three])?;
    let replies: Step<Vec<Value>> = [&searched, &before, &after]
        .into_iter()
        .map(|call| Ok(status(&call.reply()?)))
        .collect();
    t.check(
        READ,
        &after,
        json!(replies?),
        json!(["ok", "ok", "withheld"]),
    );
    Ok(())
}

pub fn scenario() -> Scenario {
    let mut unguarded = Unguarded::new("文書を厳しくしない");
    for (name, tighten, _) in DOCS {
        let row = json!({"name": format!("{name}を厳しくしない"), "product": "wmh", "op": "visibility",
            "do": "rewrite_call", "input": {"set": {"$.ai": {"all": "allow"}}}});
        let at: &'static [&'static str] = vec![tighten].leak();
        unguarded = unguarded.fault(at, row);
    }
    let unguarded = unguarded.falls(READ, json!(["ok", "ok", "ok"]));
    let title = "同じ会話の違うTurnから始まる変化が二つたまった後も、codexはkbpを読める";
    let draft = Scenario::draft("S5-kbp-two-changes", &["IGK-5"], title);
    delivering(draft)
        .uses(&["wmh", "kbp", "acz"])
        .checks(&[READ])
        .unguarded(unguarded)
        .steps(steps)
}
