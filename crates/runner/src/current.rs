//! 今の指示として渡すのは、適用中のものだけか（S3、IGK-9）。古いものと採用前の案は、そうと分かるか。
//!
//! 段ごとに、担当が今のものを引き、参照でも開いて、表にする。守りを外すと、置き換えが保存されず、
//! 古いものが、今のものとして残る。

use serde_json::{Value, json};

use crate::actor::list;
use crate::adoption::{DRAFT, retired, revised};
use crate::plan::Unguarded;
use crate::round::Story;
use crate::scenario::Scenario;
use crate::sends::{first, proposing};
use crate::trial::{Step, Trial};

pub fn all() -> Vec<Scenario> {
    vec![knowledge()]
}

/// 段の名前と、見る所ごとの値。
type Row = (&'static str, &'static [&'static str]);
/// 守りを外すと変わる所。段の名前、見る所の番号、値。
type Lost = (&'static str, usize, &'static str);

/// 見る所の1つについての、段ごとの値。
fn column(rows: &[Row], lost: &[Lost], at: usize) -> Value {
    let cell = |(stage, cells): &Row| {
        let lost = lost.iter().find(|one| one.0 == *stage && one.1 == at);
        (*stage, json!(lost.map_or(cells[at], |one| one.2)))
    };
    rows.iter().map(cell).collect()
}

/// `名前@版:状態`。今の版でなければ、状態の代わりに `前の版` と書く。古い版の状態が、いつのものかは、
/// 約束にないため。置き換えられたものには、後のものを付ける。並びは比べない。
fn told<'v>(story: &Story, items: impl IntoIterator<Item = &'v Value>) -> String {
    let one = |item: &Value| {
        let on = item["ref"].as_str().unwrap_or("参照なし");
        let on = on.split('@').next().unwrap_or(on);
        let head = format!("{on}@{}", item["version"]);
        if item["changed"] == true || item["version"] != item["current_version"] {
            return format!("{head}:前の版");
        }
        let state = item["state"].as_str().unwrap_or("状態なし");
        let next = item["replaced_by"].as_str().map(|next| format!("→{next}"));
        format!("{head}:{state}{}", next.unwrap_or_default())
    };
    let mut found: Vec<String> = items
        .into_iter()
        .map(|item| story.name_in(&one(item)))
        .collect();
    found.sort();
    found.join(" ")
}

const KNOWLEDGE: [&str; 2] = ["照合に出る知識", "参照で開いたもの"];
const REPLACE: &str = "置き換える";
const RETIRE: &str = "廃止する";
/// KとLは知識、NはKの後の知識。案のAからCはK、DはN、EはLのもので、Xは採用しない。
#[rustfmt::skip]
const STAGES: [Row; 8] = [
    ("案を出す", &["L@1:current", "L@1:current 案A@1:open"]),
    ("採用する", &["K@1:current L@1:current", "K@1:current L@1:current 案A@1:accepted"]),
    ("改訂と別の案を出す", &["K@1:current L@1:current",
     "K@1:current L@1:current 案A@1:accepted 案B@1:open 案X@1:open"]),
    ("差し戻しと却下", &["K@1:current L@1:current",
     "K@1:current L@1:current 案A@1:accepted 案B@1:returned 案X@1:rejected"]),
    ("改訂を採用する", &["K@2:current L@1:current",
     "K@1:前の版 K@2:current L@1:current 案A@1:accepted 案B@1:returned 案C@1:accepted 案X@1:rejected"]),
    ("置き換えの案を出す", &["K@2:current L@1:current",
     "K@1:前の版 K@2:current L@1:current 案A@1:accepted 案B@1:returned 案C@1:accepted 案D@1:open 案X@1:rejected"]),
    (REPLACE, &["L@1:current N@1:current",
     "K@1:前の版 K@2:superseded→N@1 L@1:current N@1:current 案A@1:accepted 案B@1:returned 案C@1:accepted 案D@1:accepted 案X@1:rejected"]),
    (RETIRE, &["N@1:current",
     "K@1:前の版 K@2:superseded→N@1 L@1:retired N@1:current 案A@1:accepted 案B@1:returned 案C@1:accepted 案D@1:accepted 案E@1:accepted 案X@1:rejected"]),
];
#[rustfmt::skip]
const KEPT_OLD: [Lost; 4] = [
    (REPLACE, 0, "K@2:current L@1:current"),
    (REPLACE, 1, "K@1:前の版 K@2:current L@1:current 案A@1:accepted 案B@1:returned 案C@1:accepted 案D@1:open 案X@1:rejected"),
    (RETIRE, 0, "K@2:current L@1:current"),
    (RETIRE, 1, "K@1:前の版 K@2:current L@1:current 案A@1:accepted 案B@1:returned 案C@1:accepted 案D@1:open 案E@1:open 案X@1:rejected"),
];

fn knowledge() -> Scenario {
    let title =
        "知識を採用、改訂、置き換え、廃止し、採用前と差し戻しの案も置いて、段ごとに照合する";
    let stop = |label: &str| {
        json!({"name": format!("{label}ことを止める"), "product": "kbp", "op": "proposal accept",
               "contains": format!("{label}.json"), "do": "stop_before"})
    };
    let unguarded = Unguarded::new("置き換えと廃止の採用を、保存の前に止める")
        .fault(&[REPLACE], stop(REPLACE))
        .fault(&[RETIRE], stop(RETIRE))
        .falls(KNOWLEDGE[0], column(&STAGES, &KEPT_OLD, 0))
        .falls(KNOWLEDGE[1], column(&STAGES, &KEPT_OLD, 1));
    let draft = Scenario::draft("S3-current-kbp", &["IGK-9"], title).uses(&["wmh", "kbp"]);
    let proposals = ["案L", "案A", "案B", "案X", "案C", "案D", "案E"];
    let draft = proposals
        .into_iter()
        .fold(draft, |draft, at| draft.allow(proposing(at)));
    let guarded = draft.checks(&KNOWLEDGE).unguarded(unguarded);
    guarded.steps(play_knowledge)
}

fn play_knowledge(t: &Trial) -> Step<()> {
    let story = &Story::new(t, true)?;
    let stage = &story.stage;
    // 版ごとに、対象の語を替える。前の版が、自分の語で照合に出れば分かる。
    let (one, two) = ("[赤銅]", "[青銅]");
    let new = |word: &str, topics| DRAFT.replace("架空の", word).replace("[架空]", topics);
    let propose = |name: &'static str, text: String| {
        let made = stage.proposal(name, &text)?;
        story.name(&made.0, name);
        Step::Ok(made)
    };
    let judge = |verb, (on, rev): &(String, String)| {
        let words = ["proposal", verb, &format!("{on}@1"), "--expect", rev];
        let ask = stage.person.ask("kbp", &format!("案の{verb}"), &words);
        stage.change(ask.input(json!({"reason": "架空の訳"})))
    };
    let mut table = [json!({}), json!({})];
    let mut last = None;
    let mut look = |at: &str, refs: &[&str]| {
        let ask = stage.agent.ask("kbp", &format!("{at}（照合）"), &["match"]);
        let call = ask.input(json!({"title": "赤銅と青銅の作業"})).run()?;
        // 照合は、省いた件数を示さない。
        let found = call.succeeded()?.reply()?["data"]["items"].clone();
        let words = [&["resolve"], refs].concat();
        let ask = stage.agent.ask("kbp", &format!("{at}（開く）"), &words);
        let opened = ask.run()?;
        table[0][at] = json!(told(story, list(&found)));
        table[1][at] = json!(told(story, list(&opened.whole()?["data"]["items"])));
        last = Some(opened);
        Step::Ok(())
    };

    let l = stage.accepted("Lを採用する", &propose("案L", new("別の", one))?)?;
    story.name(&l, "L");
    let l = &*format!("{l}@1");
    let a = propose("案A", new("架空の", one))?;
    look(STAGES[0].0, &[l, &a.0])?;
    let k = stage.accepted(STAGES[1].0, &a)?;
    story.name(&k, "K");
    let [k1, k2] = &[1, 2].map(|version| format!("{k}@{version}"));
    look(STAGES[1].0, &[l, &a.0, k1])?;
    let revise = || revised(k1).replace("[架空]", two);
    let (b, x) = (
        propose("案B", revise())?,
        propose("案X", new("却下の", two))?,
    );
    let mut refs = vec![l, k1, &*a.0, &*b.0, &*x.0];
    look(STAGES[2].0, &refs)?;
    judge("return", &b)?;
    judge("reject", &x)?;
    look(STAGES[3].0, &refs)?;
    let c = propose("案C", revise())?;
    stage.accepted(STAGES[4].0, &c)?;
    refs.extend([&**k2, &*c.0]);
    look(STAGES[4].0, &refs)?;
    let later = new("後の", two).replace("replaces: []", &format!("replaces: [{k2}]"));
    let d = propose("案D", later)?;
    refs.push(&d.0);
    look(STAGES[5].0, &refs)?;
    // 守りを外すと、返事がない。
    let replaced = stage.accept(REPLACE, &d)?.reply().unwrap_or_default();
    let n = first(&replaced, "knowledge").ok();
    let n = n.map(|n| (story.name(&n, "N"), format!("{n}@1")).1);
    refs.extend(n.as_deref());
    look(REPLACE, &refs)?;
    let e = propose("案E", retired(l))?;
    stage.accept(RETIRE, &e)?;
    refs.push(&e.0);
    look(RETIRE, &refs)?;

    let call = last.ok_or("開いていない")?;
    for (at, (name, seen)) in KNOWLEDGE.iter().zip(table).enumerate() {
        t.check(name, &call, seen, column(&STAGES, &[], at));
    }
    Ok(())
}
