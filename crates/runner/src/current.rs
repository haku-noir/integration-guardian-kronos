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
use crate::scenarios::Stage;
use crate::sends::{first, proposing};
use crate::trial::{Step, Trial};

pub fn all() -> Vec<Scenario> {
    vec![knowledge(), work()]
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
/// 約束にないため。置き換えられたものには、後のものを付ける。並びは比べない。検索では、当たった所の文も付ける。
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

const WORK: [&str; 6] = [
    "普段の検索",
    "--all を付けた検索",
    "今のものに絞った一覧",
    "担当に届く資料と、未決の問い",
    "文書を使っているもの",
    "参照で開いた前の版",
];
const DRAFTED: &str = "取り消して、下書きを足す";
const REPLACED: &str = "決め直して、置き換える";
const REJECTED: &str = "後の文書を却下する";
/// 「後」は、文書の後の文書。置き換えた資料、下書き、却下の資料は、作業の資料に入れていない。どう示すかが、
/// 約束にないため。
#[rustfmt::skip]
const PAGES: [Row; 5] = [
    ("始め", &["文書@1:current「赤銅の手順」", "文書@1:current「赤銅の手順」", "文書@1:current",
     "問い@1:open 文書@1:同じ", "作業@1:ready:input→文書@1", ""]),
    ("決めて、版を進める", &["問い@1:resolved「黒銅の答え」 文書@2:current「青銅の手順」",
     "問い@1:resolved「黒銅の答え」 文書@2:current「青銅の手順」", "問い@1:resolved 文書@2:current",
     "文書@1:変わった", "作業@1:ready:input→文書@1:違う版", "文書@1:current:赤銅の手順"]),
    (DRAFTED, &["後@1:draft「黄銅の手順」 文書@2:current「青銅の手順」",
     "後@1:draft「黄銅の手順」 文書@2:current「青銅の手順」", "文書@2:current",
     "問い@2:open 文書@1:変わった", "作業@1:ready:input→文書@1:違う版",
     "問い@1:open:黒銅の答え 文書@1:current:赤銅の手順"]),
    (REPLACED, &["問い@2:resolved「白銅の答え」 後@1:current「黄銅の手順」",
     "問い@2:resolved「白銅の答え」 後@1:current「黄銅の手順」 文書@2:replaced→後「青銅の手順」",
     "問い@2:resolved 後@1:current", "文書@1:変わった",
     "作業@1:ready:input→文書@1:違う版 文書@2:replaced:replaced_by→後",
     "問い@1:resolved:黒銅の答え 文書@1:replaced:赤銅の手順"]),
    (REJECTED, &["問い@2:resolved「白銅の答え」",
     "問い@2:resolved「白銅の答え」 後@1:rejected「黄銅の手順」 文書@2:replaced→後「青銅の手順」",
     "問い@2:resolved", "文書@1:変わった",
     "作業@1:ready:input→文書@1:違う版 文書@2:replaced:replaced_by→後",
     "問い@1:resolved:黒銅の答え 文書@1:replaced:赤銅の手順"]),
];
#[rustfmt::skip]
const OLD_PAGES: [Lost; 11] = [
    (DRAFTED, 2, "後@1:draft 文書@2:current"),
    (REPLACED, 0, "問い@2:resolved「白銅の答え」 後@1:current「黄銅の手順」 文書@2:current「青銅の手順」"),
    (REPLACED, 1, "問い@2:resolved「白銅の答え」 後@1:current「黄銅の手順」 文書@2:current「青銅の手順」"),
    (REPLACED, 2, "問い@2:resolved 後@1:current 文書@2:current"),
    (REPLACED, 4, "作業@1:ready:input→文書@1:違う版"),
    (REPLACED, 5, "問い@1:resolved:黒銅の答え 文書@1:current:赤銅の手順"),
    (REJECTED, 0, "問い@2:resolved「白銅の答え」 文書@2:current「青銅の手順」"),
    (REJECTED, 1, "問い@2:resolved「白銅の答え」 後@1:rejected「黄銅の手順」 文書@2:current「青銅の手順」"),
    (REJECTED, 2, "問い@2:resolved 文書@2:current"),
    (REJECTED, 4, "作業@1:ready:input→文書@1:違う版"),
    (REJECTED, 5, "問い@1:resolved:黒銅の答え 文書@1:current:赤銅の手順"),
];

fn work() -> Scenario {
    let title = "決定を取り消して決め直し、文書の版を進めて置き換え、下書きも置いて、段ごとに引く";
    let stop = json!({"name": "置き換えを止める", "product": "wmh", "op": "doc revise",
                      "contains": format!("{REPLACE}.json"), "do": "stop_before"});
    let widen = json!({"name": "絞り込みを外す", "product": "wmh", "op": "list", "contains": "doc",
                       "nth": 3, "do": "rewrite_call", "args": {"remove": ["--state"]}});
    let about = "文書の置き換えを、保存の前に止める。下書きがあるときの一覧で、絞り込みを外す";
    let unguarded = Unguarded::new(about)
        .fault(&[REPLACE], stop)
        .fault(&["取り消して、下書きを足す（文書の一覧）"], widen);
    let fallen = [0, 1, 2, 4, 5].into_iter();
    let unguarded = fallen.fold(unguarded, |all, at| {
        all.falls(WORK[at], column(&PAGES, &OLD_PAGES, at))
    });
    let draft = Scenario::draft("S3-current-wmh", &["IGK-9"], title).uses(&["wmh"]);
    let guarded = draft.checks(&WORK).unguarded(unguarded);
    guarded.steps(play_work)
}

fn play_work(t: &Trial) -> Step<()> {
    let story = &Story::new(t, false)?;
    let Stage { person, agent, .. } = &story.stage;
    let add = |name, body, state| {
        let input = json!({"title": "架空の手引き", "body": body, "state": state});
        story.made(&story.user(name, "doc add", input)?, "doc", name)
    };
    let expect = |label: &str, verb: &str, on: &str| {
        let (_, item) = story.show(&format!("{label}前"), on)?;
        Step::Ok(format!("{verb} {on} --expect {}", item["rev"]))
    };
    let revise =
        |label: &str, on: &str, input| story.user(label, &expect(label, "doc revise", on)?, input);

    let doc = &add("文書", "赤銅の手順", "current")?;
    let task = json!({"title": "架空の作業", "purpose": "目的", "scope": "範囲", "ready": true,
                      "conditions": ["条件"], "assignee": story.stage.lead,
                      "inputs": [format!("{doc}@1")]});
    let task = &story.made(&story.user("頼む", "task add", task)?, "task", "作業")?;
    let question = json!({"kind": "decide", "to": story.stage.admin, "title": "架空の問い",
                          "text": "どちらか", "links": [task]});
    let question = story.by(agent, "尋ねる", "question ask", question)?;
    let question = &story.made(&question, "question", "問い")?;
    let conclude = |label: &str, text| {
        let words = expect(label, "question conclude", question)?;
        story.user(label, &words, json!({ "text": text }))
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
        let brief = called.whole()?;
        let part = |key: &str| brief["data"]["sections"][key]["items"].clone();
        let input = |one: &Value| {
            let changed = ["同じ", "変わった"][usize::from(one["changed"] == true)];
            format!("{}:{changed}", text(&one["ref"]))
        };
        let open = |one: &Value| format!("{}:{}", text(&one["ref"]), text(&one["state"]));
        let (inputs, questions) = (part("inputs"), part("open_questions"));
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
            sorted(
                story,
                list(&inputs).map(input).chain(list(&questions).map(open)),
            ),
            sorted(story, links.iter().flat_map(list).map(link)),
            sorted(story, old.into_iter()),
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
    let later = &*add("後", "黄銅の手順", "draft")?;
    let olds = [&**doc, &**question];
    look(DRAFTED, 2, Some(later), &olds)?;
    conclude("決め直す", "白銅の答え")?;
    revise("後のものを使い始める", later, json!({"state": "current"}))?;
    let words = expect(REPLACE, "doc revise", doc)?;
    let words: Vec<&str> = words.split(' ').collect();
    let input = json!({"state": "replaced", "replaced_by": later});
    // 守りを外すと、返事がない。
    person
        .ask("wmh", REPLACE, &words)
        .op(&t.id())
        .input(input)
        .run()?;
    look(REPLACED, 2, Some(later), &olds)?;
    revise("却下する", later, json!({"state": "rejected"}))?;
    look(REJECTED, 2, Some(later), &olds)?;

    let call = last.ok_or("読んでいない")?;
    for (at, (name, seen)) in WORK.iter().zip(table).enumerate() {
        t.check(name, &call, seen, column(&PAGES, &[], at));
    }
    Ok(())
}

/// 文字列。なければ、その値のまま示す。
fn text(value: &Value) -> String {
    value.as_str().map_or(value.to_string(), str::to_owned)
}
