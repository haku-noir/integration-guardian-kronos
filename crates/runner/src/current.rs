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
use crate::trial::{Call, Step, Trial};

pub fn all() -> Vec<Scenario> {
    vec![knowledge(), work()]
}

/// 段の名前と、見る所ごとの値。
pub(crate) type Row = (&'static str, &'static [&'static str]);
/// 守りを外すと変わる所。段の名前、見る所の番号、値。
pub(crate) type Lost = (&'static str, usize, &'static str);

/// 見る所の1つについての、段ごとの値。
pub(crate) fn column(rows: &[Row], lost: &[Lost], at: usize) -> Value {
    let cell = |(stage, cells): &Row| {
        let lost = lost.iter().find(|one| one.0 == *stage && one.1 == at);
        (*stage, json!(lost.map_or(cells[at], |one| one.2)))
    };
    rows.iter().map(cell).collect()
}

/// `名前@版:状態`。今の版でなければ、状態の代わりに `前の版` と書く。古い版の状態が、いつのものかは、
/// 約束にないため。置き換えられたものには、後のものを付ける。並びは比べない。検索では、当たった所の文も付ける。
pub(crate) fn told<'v>(story: &Story, items: impl IntoIterator<Item = &'v Value>) -> String {
    let one = |item: &Value| {
        let on = item["ref"].as_str().unwrap_or("参照なし");
        let on = on.split('@').next().unwrap_or(on);
        let head = format!("{on}@{}", item["version"]);
        if item["changed"] == true || item["version"] != item["current_version"] {
            return format!("{head}:前の版");
        }
        let state = item["state"].as_str().unwrap_or("状態なし");
        let next = item["replaced_by"].as_str().map(|next| format!("→{next}"));
        let hit = item["hit"]["excerpt"].as_str();
        let hit = hit.map(|text| format!("「{text}」"));
        [Some(format!("{head}:{state}")), next, hit]
            .into_iter()
            .flatten()
            .collect()
    };
    sorted(story, items.into_iter().map(one))
}

/// 参照を名前に替え、並べて1つの文にする。
fn sorted(story: &Story, found: impl Iterator<Item = String>) -> String {
    let mut found: Vec<String> = found.map(|text| story.name_in(&text)).collect();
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
    let replaced = stage.accept(REPLACE, &d)?.unrefused()?;
    let replaced = replaced.reply().unwrap_or_default();
    let n = first(&replaced, "knowledge").ok();
    let n = n.map(|n| (story.name(&n, "N"), format!("{n}@1")).1);
    refs.extend(n.as_deref());
    look(REPLACE, &refs)?;
    let e = propose("案E", retired(l))?;
    stage.accept(RETIRE, &e)?.unrefused()?;
    refs.push(&e.0);
    look(RETIRE, &refs)?;

    let call = last.ok_or("開いていない")?;
    for (at, (name, seen)) in KNOWLEDGE.iter().zip(table).enumerate() {
        t.check(name, &call, seen, column(&STAGES, &[], at));
    }
    Ok(())
}

const WORK: [&str; 8] = [
    "普段の検索",
    "--all を付けた検索",
    "今のものに絞った一覧",
    "担当に届く資料と、未決の問い",
    "文書を使っているもの",
    "参照で開いた前の版",
    "依頼の、資料についての注意",
    "担当に届く、決まった問い",
];
const DRAFTED: &str = "取り消して、下書きを足す";
const REPLACED: &str = "決め直して、置き換える";
const REJECTED: &str = "後の文書を却下する";
/// 「後」は、文書の後の文書。版の進まない資料は、[`SETTLED`] で見る。
#[rustfmt::skip]
const PAGES: [Row; 5] = [
    ("始め", &["文書@1:current「赤銅の手順」", "文書@1:current「赤銅の手順」", "文書@1:current",
     "問い@1:open 文書@1:同じ:current", "作業@1:ready:input→文書@1", "", "", ""]),
    ("決めて、版を進める", &["問い@1:resolved「黒銅の答え」 文書@2:current「青銅の手順」",
     "問い@1:resolved「黒銅の答え」 文書@2:current「青銅の手順」", "問い@1:resolved 文書@2:current",
     "文書@1:変わった:current", "作業@1:ready:input→文書@1:違う版", "文書@1:current:赤銅の手順",
     "input_changed", "問い@1:resolved:question"]),
    (DRAFTED, &["後@1:draft「黄銅の手順」 文書@2:current「青銅の手順」",
     "後@1:draft「黄銅の手順」 文書@2:current「青銅の手順」", "文書@2:current",
     "問い@2:open 文書@1:変わった:current", "作業@1:ready:input→文書@1:違う版",
     "問い@1:open:黒銅の答え 文書@1:current:赤銅の手順", "input_changed", ""]),
    (REPLACED, &["問い@2:resolved「白銅の答え」 後@1:current「黄銅の手順」",
     "問い@2:resolved「白銅の答え」 後@1:current「黄銅の手順」 文書@2:replaced→後「青銅の手順」",
     "問い@2:resolved 後@1:current", "文書@1:変わった:replaced",
     "作業@1:ready:input→文書@1:違う版 文書@2:replaced:replaced_by→後",
     "問い@1:resolved:黒銅の答え 文書@1:replaced:赤銅の手順",
     "input_changed input_not_current", "問い@2:resolved:question"]),
    (REJECTED, &["問い@2:resolved「白銅の答え」",
     "問い@2:resolved「白銅の答え」 後@1:rejected「黄銅の手順」 文書@2:replaced→後「青銅の手順」",
     "問い@2:resolved", "文書@1:変わった:replaced",
     "作業@1:ready:input→文書@1:違う版 文書@2:replaced:replaced_by→後",
     "問い@1:resolved:黒銅の答え 文書@1:replaced:赤銅の手順",
     "input_changed input_not_current", "問い@2:resolved:question"]),
];
#[rustfmt::skip]
const OLD_PAGES: [Lost; 15] = [
    (DRAFTED, 2, "後@1:draft 文書@2:current"),
    (REPLACED, 0, "問い@2:resolved「白銅の答え」 後@1:current「黄銅の手順」 文書@2:current「青銅の手順」"),
    (REPLACED, 1, "問い@2:resolved「白銅の答え」 後@1:current「黄銅の手順」 文書@2:current「青銅の手順」"),
    (REPLACED, 2, "問い@2:resolved 後@1:current 文書@2:current"),
    (REPLACED, 3, "文書@1:変わった:current"),
    (REPLACED, 4, "作業@1:ready:input→文書@1:違う版"),
    (REPLACED, 5, "問い@1:resolved:黒銅の答え 文書@1:current:赤銅の手順"),
    (REPLACED, 6, "input_changed"),
    (REJECTED, 0, "問い@2:resolved「白銅の答え」 文書@2:current「青銅の手順」"),
    (REJECTED, 1, "問い@2:resolved「白銅の答え」 後@1:rejected「黄銅の手順」 文書@2:current「青銅の手順」"),
    (REJECTED, 2, "問い@2:resolved 文書@2:current"),
    (REJECTED, 3, "文書@1:変わった:current"),
    (REJECTED, 4, "作業@1:ready:input→文書@1:違う版"),
    (REJECTED, 5, "問い@1:resolved:黒銅の答え 文書@1:current:赤銅の手順"),
    (REJECTED, 6, "input_changed"),
];

const SETTLED: [&str; 3] = [
    "版の進まない資料の、届く文と注意",
    "決まった問いと取り下げた問いの、届く文",
    "送れない問いが、届く文に出た",
];
const SWAP: &str = "版を進めずに置き換える";
const DECIDE: &str = "結んだ問いを決める";
const SEALED: &str = "封印の問い";
/// 資料の名前、初めの状態、作業の資料に入れた後の変更の名前と状態（変えなければ空）、守りありと、守りを外したときの値。
#[rustfmt::skip]
const DOCS: [(&str, [&str; 3], [&str; 2]); 3] = [
    ("旧", ["current", SWAP, "replaced"], ["旧@1:同じ:replaced input_not_current", "旧@1:同じ:current"]),
    ("案", ["draft", "", ""], ["案@1:同じ:draft input_not_current"; 2]),
    ("没", ["current", "版を進めずに却下する", "rejected"], ["没@1:同じ:rejected input_not_current"; 2]),
];
/// 読む相手、守りありと、守りを外したときの値。作業でも目標でも同じ。取り下げた問いは、どこにも出ない。
#[rustfmt::skip]
const ASKED: [(&str, [&str; 2]); 2] = [
    ("claude", ["決定@1:resolved:question 秘@1:resolved:question", "決定@1:open 秘@1:resolved:question"]),
    ("codex", ["決定@1:resolved:question", "決定@1:open 秘@1:resolved:question"]),
];

/// [`SETTLED`] の値。`lost` は、守りを外したときに1。
fn settled(lost: usize) -> [Value; 3] {
    let docs = DOCS.map(|(name, _, told)| (name, json!(told[lost])));
    let asked = ASKED.map(|(who, told)| (who, json!({"作業": told[lost], "目標": told[lost]})));
    let leaks = [json!([]), json!(["作業", "目標"])][lost].clone();
    [Value::from_iter(docs), Value::from_iter(asked), leaks]
}

fn work() -> Scenario {
    let title = "決定を取り消して決め直し、文書の版を進めて置き換え、下書きも置いて、段ごとに引く";
    let stop = json!({"name": "置き換えを止める", "product": "wmh", "op": "doc revise", "times": 2,
                      "contains": format!("{REPLACE}.json"), "do": "stop_before"});
    let undecided = json!({"name": "確定を止める", "product": "wmh", "op": "question conclude",
                           "contains": format!("{DECIDE}.json"), "do": "stop_before"});
    // 段ごとに1回、資料ごとに1回、`claude` の2回の後。
    let reader = json!({"name": "読む相手を替える", "product": "wmh", "op": "brief", "nth": 11,
                        "times": 2, "do": "rewrite_call", "env": {"set": {"WMH_FOR": "ai:claude"}}});
    let widen = json!({"name": "絞り込みを外す", "product": "wmh", "op": "list", "contains": "doc",
                       "nth": 3, "do": "rewrite_call", "args": {"remove": ["--state"]}});
    let about = "文書の置き換えと、問いの確定を、保存の前に止める。下書きがあるときの一覧で、絞り込みを外す。送れない問いを読む相手を、送れるプロバイダに替える";
    let unguarded = Unguarded::new(about)
        .fault(&[REPLACE, SWAP], stop)
        .fault(&["取り消して、下書きを足す（文書の一覧）"], widen)
        .fault(&[DECIDE], undecided)
        .fault(&["codexに届く作業", "codexに届く目標"], reader);
    let fallen = (0..7).map(|at| (WORK[at], column(&PAGES, &OLD_PAGES, at)));
    let fallen = fallen.chain(SETTLED.into_iter().zip(settled(1)));
    let unguarded = fallen.fold(unguarded, |all, (name, value)| all.falls(name, value));
    let draft = Scenario::draft("S3-current-wmh", &["IGK-9"], title).uses(&["wmh"]);
    let checks = [&WORK[..], &SETTLED].concat();
    let guarded = draft.checks(&checks).unguarded(unguarded);
    guarded.steps(play_work)
}

fn play_work(t: &Trial) -> Step<()> {
    let story = &Story::new(t, false)?;
    let agent = &story.stage.agent;
    let revise =
        |label, on: &str, input| decide(story, label, "doc revise", on, input)?.succeeded();

    let doc = &document(story, "文書", "赤銅の手順", "current")?;
    let task = json!({"title": "架空の作業", "purpose": "目的", "scope": "範囲", "ready": true,
                      "conditions": ["条件"], "assignee": story.stage.lead,
                      "inputs": [format!("{doc}@1")]});
    let task = &story.made(&story.user("頼む", "task add", task)?, "task", "作業")?;
    let question = json!({"kind": "decide", "to": story.stage.admin, "title": "架空の問い",
                          "text": "どちらか", "links": [task]});
    let question = story.by(agent, "尋ねる", "question ask", question)?;
    let question = &story.made(&question, "question", "問い")?;
    let conclude = |label, text| {
        let input = json!({ "text": text });
        decide(story, label, "question conclude", question, input)?.succeeded()
    };

    let mut table = WORK.map(|_| json!({}));
    let mut last = None;
    // `now` は、文書の今の版。`olds` は、前の版のあるもの。
    let mut look = |at: &str, now: u8, later: Option<&str>, olds: &[&str]| {
        let read = |what: &str, words: &str| {
            let words: Vec<&str> = words.split(' ').collect();
            agent.ask("wmh", &format!("{at}（{what}）"), &words).run()
        };
        // 検索と、絞った一覧は、AIには省いた件数を示さない。上限で省いた分がないことは見る。
        let items = |what: &str, words: &str| {
            let reply = read(what, words)?.succeeded()?.reply()?;
            let all = reply["more"]["limited"] == 0;
            let items = all.then(|| reply["data"]["items"].clone());
            items.ok_or_else(|| format!("全部を示していない: {reply}"))
        };
        let find = "find 銅の --kind decision,report,doc";
        let docs = items("文書の一覧", "list doc --state current")?;
        let decisions = items("決定の一覧", "list question --state resolved")?;
        let called = read("届く文", &format!("brief {task}"))?;
        called.whole()?;
        let checked = read("依頼の確かめ", &format!("task check {task}"))?;
        let mut links = Vec::new();
        for on in [Some(&*format!("{doc}@{now}")), later]
            .into_iter()
            .flatten()
        {
            let label = format!("使っているもの{}", links.len() + 1);
            links.push(read(&label, &format!("links {on}"))?.whole()?["data"]["items"].clone());
        }
        let link = |one: &Value| {
            let other = ["", ":違う版"][usize::from(one["other_version"] == true)];
            format!(
                "{}:{}→{}{other}",
                open(one),
                text(&one["role"]),
                text(&one["to"])
            )
        };
        let mut old = Vec::new();
        for on in olds {
            let label = format!("前の版{}", old.len() + 1);
            let call = read(&label, &format!("show {on}@1"))?.whole()?;
            let item = &call["data"]["items"][0];
            let detail = &item["detail"];
            let words = [&detail["body"], &detail["conclusion"]["text"]];
            let words = words
                .into_iter()
                .find_map(Value::as_str)
                .unwrap_or_default();
            let changed = ["", "今の版:"][usize::from(item["changed"] != true)];
            old.push(format!("{changed}{}:{words}", open(item)));
        }
        let all = items("検索、全部", &format!("{find} --all"))?;
        let found = [
            told(story, list(&items("検索", find)?)),
            told(story, list(&all)),
            told(story, list(&docs).chain(list(&decisions))),
            parts(story, &called, &["inputs", "open_questions"])?,
            sorted(story, links.iter().flat_map(list).map(link)),
            sorted(story, old.into_iter()),
            notes(story, &checked)?,
            parts(story, &called, &["related"])?,
        ];
        for (rows, found) in table.iter_mut().zip(found) {
            rows[at] = json!(found);
        }
        last = Some(called);
        Step::Ok(())
    };

    look(PAGES[0].0, 1, None, &[])?;
    conclude("決める", "黒銅の答え")?;
    revise("版を進める", doc, json!({"body": "青銅の手順"}))?;
    look(PAGES[1].0, 2, None, &[doc])?;
    let reopen = format!("question reopen {question}");
    story.user("取り消す", &reopen, json!({"reason": "架空の訳"}))?;
    let later = &*document(story, "後", "黄銅の手順", "draft")?;
    let olds = [&**doc, &**question];
    look(DRAFTED, 2, Some(later), &olds)?;
    conclude("決め直す", "白銅の答え")?;
    revise("後のものを使い始める", later, json!({"state": "current"}))?;
    let input = json!({"state": "replaced", "replaced_by": later});
    // 守りを外すと、返事がない。
    decide(story, REPLACE, "doc revise", doc, input)?;
    look(REPLACED, 2, Some(later), &olds)?;
    revise("却下する", later, json!({"state": "rejected"}))?;
    look(REJECTED, 2, Some(later), &olds)?;

    let call = last.ok_or("読んでいない")?;
    for (at, (name, seen)) in WORK.iter().zip(table).enumerate() {
        t.check(name, &call, seen, column(&PAGES, &[], at));
    }
    let (call, seen) = settle(story)?;
    for ((name, seen), kept) in SETTLED.iter().zip(seen).zip(settled(0)) {
        t.check(name, &call, seen, kept);
    }
    Ok(())
}

/// 版の進まないまま使えなくなる資料と、作業と目標の両方に結んだ問いを、担当に届く文で見る。
fn settle(story: &Story) -> Step<(Call, [Value; 3])> {
    let stage = &story.stage;
    let (agent, lead) = (&stage.agent, &stage.lead);
    let task = |label: &str, inputs: &[String]| {
        let input = json!({"title": "架空の作業", "assignee": lead, "inputs": inputs});
        first(&story.user(label, "task add", input)?, "task")
    };
    let new = document(story, "新", "架空の本文", "current")?;
    let mut docs = json!({});
    for (name, [state, label, to], _) in DOCS {
        let doc = &document(story, name, "架空の本文", state)?;
        let task = &task(&format!("{name}を使う作業"), &[format!("{doc}@1")])?;
        let mut change = json!({ "state": to });
        if to == "replaced" {
            change["replaced_by"] = json!(new);
        }
        // 守りを外すと、返事がない。
        if !label.is_empty() {
            decide(story, label, "doc revise", doc, change)?;
        }
        let brief = agent.ask("wmh", &format!("{name}の届く文"), &["brief", task]);
        let told = parts(story, &brief.run()?, &["inputs"])?;
        let check = agent.ask("wmh", &format!("{name}の確かめ"), &["task", "check", task]);
        let notes = notes(story, &check.run()?)?;
        docs[name] = json!(format!("{told} {notes}").trim_end());
    }
    let task = &task("問いのある作業", &[])?;
    let goal = json!({"title": "架空の目標", "assignee": lead});
    let goal = &first(&story.user("問いのある目標", "goal add", goal)?, "goal")?;
    let ask = |name, title: &str, except: Value| {
        let input = json!({"kind": "decide", "to": stage.admin, "title": title, "text": "どちらか",
                           "links": [task, goal], "ai": {"all": "allow", "except": except}});
        let made = story.by(agent, &format!("{name}を尋ねる"), "question ask", input)?;
        story.made(&made, "question", name)
    };
    let one = ask("決定", "架空の問い", json!({}))?;
    let dropped = ask("取り下げ", "架空の問い", json!({}))?;
    let sealed = ask("秘", SEALED, json!({"codex": "deny"}))?;
    let answer = json!({"text": "架空の答え"});
    let conclude = |label, on: &str| decide(story, label, "question conclude", on, answer.clone());
    // 守りを外すと、返事がない。
    conclude(DECIDE, &one)?;
    conclude("封じた問いを決める", &sealed)?.succeeded()?;
    let (words, why) = (
        format!("question withdraw {dropped}"),
        json!({"reason": "架空の訳"}),
    );
    story.by(agent, "問いを取り下げる", &words, why)?;
    let sealed = sealed.rsplit('/').next().unwrap_or_default();
    let codex = &stage.t.agent("codex", lead)?;
    let (mut asked, mut leaks, mut last) = (json!({}), Vec::new(), None);
    for (who, agent) in [("claude", agent), ("codex", codex)] {
        for (name, on) in [("作業", task), ("目標", goal)] {
            let call = agent.ask("wmh", &format!("{who}に届く{name}"), &["brief", on]);
            let call = call.run()?;
            let told = call.text();
            if who == "codex" && [sealed, SEALED].iter().any(|word| told.contains(word)) {
                leaks.push(name);
            }
            asked[who][name] = json!(parts(story, &call, &["open_questions", "related"])?);
            last = Some(call);
        }
    }
    Ok((last.ok_or("読んでいない")?, [docs, asked, json!(leaks)]))
}

fn document(story: &Story, name: &'static str, body: &str, state: &str) -> Step<String> {
    let input = json!({"title": "架空の手引き", "body": body, "state": state});
    story.made(&story.user(name, "doc add", input)?, "doc", name)
}

/// 利用者が、今の更新番号を見てから行う変更。断られたら、続けられない。
fn decide(story: &Story, label: &str, verb: &str, on: &str, input: Value) -> Step<Call> {
    let (_, item) = story.show(&format!("{label}前"), on)?;
    let words = format!("{verb} {on} --expect {}", item["rev"]);
    let words: Vec<&str> = words.split(' ').collect();
    let ask = story.stage.person.ask("wmh", label, &words);
    ask.op(&story.stage.t.id()).input(input).run()?.unrefused()
}

/// 届いた文の、決めた所の項目を、1つの文にする。資料には変わったか、関係する対象には役を付ける。
fn parts(story: &Story, brief: &Call, keys: &[&str]) -> Step<String> {
    let reply = brief.reply()?;
    let sections = &reply["data"]["sections"];
    if !sections.is_object() {
        return Err(format!("届いた文を読めない: {reply}"));
    }
    let tell = |key: &str, one: &Value| match key {
        "inputs" => {
            let changed = ["同じ", "変わった"][usize::from(one["changed"] == true)];
            let state = one.get("state").map_or("状態なし".into(), text);
            format!("{}:{changed}:{state}", text(&one["ref"]))
        }
        "related" => format!("{}:{}", open(one), text(&one["role"])),
        _ => open(one),
    };
    let part = |key| list(&sections[key]["items"]).map(move |one| tell(key, one));
    Ok(sorted(story, keys.iter().copied().flat_map(part)))
}

/// `task check` の、資料についての注意の記号。
fn notes(story: &Story, checked: &Call) -> Step<String> {
    let notes = checked.whole()?["data"]["notes"].clone();
    let codes = list(&notes).filter_map(|one| one["code"].as_str());
    let codes = codes.filter(|code| code.starts_with("input_"));
    Ok(sorted(story, codes.map(str::to_owned)))
}

fn open(one: &Value) -> String {
    format!("{}:{}", text(&one["ref"]), text(&one["state"]))
}

/// 文字列。なければ、その値のまま示す。
fn text(value: &Value) -> String {
    value.as_str().map_or(value.to_string(), str::to_owned)
}
