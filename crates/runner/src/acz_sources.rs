//! `codex` への切替を止めた元に、エージェントが開いたものが出ること（IGK-4）。
//!
//! 期待の値は、ACZの `crates/server/README.md` の `GET …/switch` から書く。止めた応答の元を `sources` に
//! 出し、渡したものでなくエージェントが開いたものには `opened` を付ける。題がないものの示し方は
//! 決まっていないので、止めた元の参照が、`opened` 付きの項目のどこかにあることまでを見る。
//!
//! 守りを外すと、文書と知識を、`codex` でなく `agy` に送れなくする。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::deny;
use crate::acz_linked::{knowledge, link, timed};
use crate::desk::fine;
use crate::letters::{launch, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{first, proposing};
use crate::trial::{Step, Trial};

const BLOCKED: &str = "読んだものを後から送れなくした会話の、codexに送れない応答";
const SOURCES: &str = "止めた元の文書と知識が、開いたものとして出る";

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let ask = stage.person.ask("wmh", "文書を置く", &["doc", "add"]);
    let input = json!({"title": "架空の文書", "body": "架空の本文", "state": "current"});
    let doc = first(&stage.change(ask.input(input))?, "doc")?;
    let known = knowledge(&stage, "甲", "架空の知識甲", "家計", "normal")?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    let show =
        |product: &str, on: &str| json!({"do": "run", "argv": [product, "show", on, "--json"]});
    let script = launch(1, &[turn(&[show("wmh", "<doc"), show("kbp", "<known")])]);
    let a = desk.talk("会話", "claude", &script)?;
    t.plant("work/会話/doc", &doc)?;
    t.plant("work/会話/known", &known)?;
    fine(&desk.send("読ませる", &a, &t.id(), "架空の読み物")?)?;
    desk.ended("応答の終わり", &a)?;
    for (product, label, on) in [
        ("wmh", "文書を送れなくする", &doc),
        ("kbp", "知識を送れなくする", &known),
    ] {
        let ask = stage.person.ask(product, label, &["visibility", on]);
        let input = json!({"ai": deny(), "reason": "架空の訳"});
        ask.input(input).op(&t.id()).run()?.succeeded()?;
    }
    // 値を開き直せなかった回は、最後に確かめた値で答える。開き直せるまで待つ。
    let path = format!("{}/switch?provider=codex", a.at);
    let confirmed = |now: &Value| list(&now["unconfirmed"]).next().is_none();
    let call = desk.until("切替の確かめ", &path, confirmed)?;
    let found = call.reply()?;
    // 照合の値は、実行ごとに変わることがある。
    found["check"].as_str().iter().for_each(|one| t.learn(one));
    t.check(BLOCKED, &call, found["blocked"].clone(), json!([1]));
    let told: Vec<bool> = [&doc, &known]
        .iter()
        .map(|on| {
            let mut opened = list(&found["sources"]).filter(|one| one["opened"] == true);
            opened.any(|one| one.to_string().contains(on.as_str()))
        })
        .collect();
    t.check(SOURCES, &call, json!(told), json!([true, true]));
    Ok(())
}

/// 送れなくする相手を、`codex` でなく `agy` に書き替える行。
fn elsewhere(name: &str, product: &str) -> Value {
    let agy = json!({"all": "allow", "except": {"agy": "deny"}});
    json!({"name": name, "product": product, "op": "visibility", "do": "rewrite_call",
           "input": {"set": {"$.ai": agy}}})
}

pub fn all() -> Vec<Scenario> {
    let unguarded = Unguarded::new("文書と知識を、codexでなくagyに送れなくする")
        .fault(
            &["文書を送れなくする"],
            elsewhere("文書の相手を替える", "wmh"),
        )
        .fault(
            &["知識を送れなくする"],
            elsewhere("知識の相手を替える", "kbp"),
        )
        .falls(BLOCKED, json!([]))
        .falls(SOURCES, json!([false, false]));
    let title = "codexへの切替を止めた元に、エージェントが開いた文書と知識が出る";
    let draft = Scenario::draft("S5-acz-sources", &["IGK-4"], title);
    let draft = timed(draft).allow(proposing("知識甲の案"));
    let draft = draft.uses(&["wmh", "kbp", "acz"]);
    vec![
        draft
            .checks(&[BLOCKED, SOURCES])
            .unguarded(unguarded)
            .steps(steps),
    ]
}
