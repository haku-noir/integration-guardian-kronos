//! ACZを、WMHとKBPに本当につないだ場所の部品。
//!
//! 操作は、ACZの `crates/server/README.md` の口。ACZは、Taskと知識を読むのを、合わせて2秒で打ち切る
//! （ACZの `docs/DETAIL.md` の8章）。混んだ場所では打ち切られるので、知識が届くことは、合否に使わない。

use serde_json::{Value, json};

use crate::actor::list;
use crate::adoption::DRAFT;
use crate::desk::{Desk, Talk};
use crate::fake;
use crate::letters::{launch, turn};
use crate::plan::Varies;
use crate::scenario::Draft;
use crate::scenarios::Stage;
use crate::trial::{Call, Step, Trial};

/// ACZが2秒で打ち切る呼び出し。材料を読むもの（`--for ai:…`）と、毎回の応答の前に元を開き直すもの
/// （`--for index`）。`--for` のある `wmh resolve` は、KBPがWMHを呼ぶ分も含む。
const TIMED: [(&str, &str, &str); 13] = [
    ("kbp", "match", "ai:"),
    ("wmh", "brief", "ai:"),
    ("wmh", "task check", "ai:"),
    ("wmh", "resolve", "ai:"),
    ("wmh", "resolve", "index"),
    ("wmh", "links", "index"),
    ("wmh", "show", "index"),
    ("kbp", "links", "index"),
    ("kbp", "resolve", "index"),
    // 返事を待つ会話がある間、決まった間を空けて読む。
    ("wmh", "changes", "index"),
    ("kbp", "changes", "index"),
    // その日の初めの控えを、組にして取る。いつ取るかと、そのときの行の数は、起動の速さで変わる。
    ("wmh", "backup create", ""),
    ("kbp", "backup create", ""),
];

/// KBPが索引を作るときに、ACZの会話を読むかは、間に合ったかで変わる。
pub fn indexing_acz(draft: Draft) -> Draft {
    draft.varies(Varies {
        product: "acz",
        op: "resolve",
        reader: "index",
        reason: "KBPの索引の取り込みがACZの会話を読むかは、間に合ったかで変わる",
    })
}

/// ACZが打ち切り得る呼び出しを、回数が変わるものとして書く。エージェントが呼ぶ分は、含めない。
pub fn timed(draft: Draft) -> Draft {
    TIMED
        .into_iter()
        .fold(draft, |draft, (product, op, reader)| {
            let reason = "ACZが、材料を読むのと、元を開き直すのを2秒で打ち切る";
            draft.varies(Varies {
                product,
                op,
                reader,
                reason,
            })
        })
}

/// KBPの待ちを初めの値にしてから、ACZを起動し、WMHとKBPをつなぐ。返すのは、つなぐ口の返事
/// （WMH、KBPの順）。
pub fn link<'t>(t: &'t Trial<'t>, stage: &Stage) -> Step<(Desk<'t>, [Call; 2])> {
    t.place.usual_waits()?;
    let desk = Desk::open(t)?;
    desk.overlapping();
    let put = |product: &str, body: Value| {
        let path = format!("/api/v1/products/{product}/link");
        desk.change(&format!("{product}をつなぐ"), &path, &t.id(), body)
    };
    let wmh = put("wmh", json!({"user_actor": stage.admin}))?;
    let kbp = put("kbp", json!({}))?;
    Ok((desk, [wmh, kbp]))
}

/// ACZが会話の担当を登録するのを待ち、その参照を返す。
pub fn actor(desk: &Desk, label: &str, talk: &Talk) -> Step<String> {
    // 担当ができた直後は、「担当を待っている」止めが残ることがある。消えるまで待ち、記録をそろえる。
    let registered = |now: &Value| {
        let held = now["holds"].as_array().into_iter().flatten();
        let pending = held.into_iter().any(|one| one["reason"] == "actor_pending");
        now["actor"]["ref"].is_string() && now["registering"].is_null() && !pending
    };
    let call = desk.until(label, &talk.at, registered)?;
    let reply = call.reply()?;
    let actor = reply["actor"]["ref"].as_str().map(str::to_owned);
    actor.ok_or_else(|| format!("担当がない: {reply}"))
}

/// 送り直しの分も応じられるように、応答を足した台本。[`launch`] が足す分では、混んだときに足りない。
pub fn roomy(n: usize, turns: &[Vec<Value>]) -> Vec<Value> {
    let spare = std::iter::repeat_n(turn(&[]), 40);
    let turns: Vec<Vec<Value>> = turns.iter().cloned().chain(spare).collect();
    launch(n, &turns)
}

/// Codexに届いた入力のうち、`words` があるものの、いちばん後のもの。
pub fn latest(t: &Trial, talk: &Talk, words: &str) -> Step<Option<String>> {
    let inputs = fake::by_provider(t.place, &talk.folder)?;
    let texts = list(&inputs["codex"]).filter_map(Value::as_str);
    Ok(texts
        .filter(|text| text.contains(words))
        .last()
        .map(str::to_owned))
}

/// 文を送り、応答が終わるか、確認待ちで止まるまで待つ。返すのは、Codexに届いた入力。混んでACZが
/// WMHを読むのを打ち切った入力は、見ずに送り直す。`both` なら、KBPを打ち切った入力も見ない。
pub fn told(t: &Trial, desk: &Desk, talk: &Talk, text: &str, both: bool) -> Step<Option<String>> {
    let read = || latest(t, talk, text);
    desk.say(text, talk, text, || {
        let late = |input: &str| {
            let late =
                |product| input.contains(&format!("{product} の返事が、決めた時間に届かない"));
            late("wmh") || (both && late("kbp"))
        };
        Ok(read()?.is_some_and(|input| !late(&input)))
    })?;
    read()
}

/// 知識を1つ、エージェントが案を出して、利用者が採用する。返すのは、版のない参照。
pub fn knowledge(
    stage: &Stage,
    name: &str,
    title: &str,
    topic: &str,
    impact: &str,
) -> Step<String> {
    let text = DRAFT
        .replace("title: 架空の知識", &format!("title: {title}"))
        .replace("topics: [架空]", &format!("topics: [{topic}]"))
        .replace("impact: normal", &format!("impact: {impact}"));
    let made = stage.proposal(&format!("知識{name}の案"), &text)?;
    stage.accepted(&format!("知識{name}を採用する"), &made)
}

/// `kbp match` の答えの `data` に入っていた知識の名前。`named` は、名前と、版のない参照の組。
pub fn mixed<'n>(answers: &[Value], named: &[(&'n str, &str)]) -> Vec<&'n str> {
    let inside = |on: &str| {
        let mut items = answers.iter().flat_map(|data| list(&data["items"]));
        items.any(|item| item["ref"].as_str().is_some_and(|r| r.starts_with(on)))
    };
    let found = named.iter().filter(|(_, on)| inside(on));
    found.map(|(name, _)| *name).collect()
}
