//! 普段の検索に出るのは、適用中の知識と、今の枝の文書だけか（S3、IGK-9、`KBP-IO.md` の2章）。
//!
//! 守りを外すと、置き換えと廃止が保存されず、文書の読み直しが断られる。古いものが、今のものとして残る。

use std::cell::RefCell;
use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use crate::adoption::{DRAFT, retired, revised};
use crate::collections::{Shelf, codes, collecting, found, rules};
use crate::current::{Lost, Row, column, told};
use crate::plan::Unguarded;
use crate::round::Story;
use crate::scenario::Scenario;
use crate::sends::{first, proposing};
use crate::trial::{Call, Step, Trial};

const REPLACE: &str = "置き換える";
const RETIRE: &str = "廃止する";
const KNOWLEDGE: [&str; 2] = ["普段の検索の知識", "--all を付けた検索の知識"];
/// KとLは知識、NはKの後の知識。
#[rustfmt::skip]
const STAGES: [Row; 6] = [
    ("案を出す", &["L@1:current", "L@1:current"]),
    ("採用する", &["K@1:current L@1:current", "K@1:current L@1:current"]),
    ("改訂の案を出す", &["K@1:current L@1:current", "K@1:current L@1:current"]),
    ("改訂を採用する", &["K@2:current L@1:current", "K@2:current L@1:current"]),
    (REPLACE, &["L@1:current N@1:current", "K@2:superseded L@1:current N@1:current"]),
    (RETIRE, &["N@1:current", "K@2:superseded L@1:retired N@1:current"]),
];
const KEPT: &str = "K@2:current L@1:current";
#[rustfmt::skip]
const OLD: [Lost; 4] = [(REPLACE, 0, KEPT), (REPLACE, 1, KEPT), (RETIRE, 0, KEPT), (RETIRE, 1, KEPT)];

const DOCUMENTS: [&str; 2] = ["検索に出た文書", "古い索引の知らせ"];
/// 守りを外すと、断られる呼び出し。
const REREAD: &str = "読み直す";
const REMOVE: &str = "外す";
/// `名前@読んだコミット:その時の色`。初めのコミットの甲と乙は赤、次の甲は青で、乙はない。
///
/// 読み直せずに答えたときの `index_stale` は、約束の一覧にない。KBPの設計（`docs/detail.md` の7章）から読んだ。
#[rustfmt::skip]
const PAGES: [Row; 7] = [
    ("登録して読む", &["乙@一:赤 甲@一:赤", ""]),
    ("直して消し、読み直しを待たない", &["乙@一:赤 甲@一:赤", "index_stale"]),
    (REREAD, &["甲@二:青", ""]),
    ("別の枝に足し、書きかけを置く", &["甲@二:青", ""]),
    ("枝を戻す", &["乙@一:赤 甲@一:赤", ""]),
    ("リポジトリが見えない", &["乙@一:赤 甲@一:赤", "collection_unreadable"]),
    (REMOVE, &["", ""]),
];
#[rustfmt::skip]
const FILES: [(&str, &str); 4] = [(":a.md", "甲"), (":b.md", "乙"), (":c.md", "丙"), (":d.md", "丁")];
const UNREAD: [Lost; 1] = [(REREAD, 0, "乙@一:赤 甲@一:赤")];

pub fn all() -> Vec<Scenario> {
    let title = "知識を改訂、置き換え、廃止し、文書を直し、消し、枝を戻して、段ごとに探す";
    let stop = |label: &str| {
        json!({"name": format!("{label}ことを止める"), "product": "kbp", "op": "proposal accept",
               "contains": format!("{label}.json"), "do": "stop_before"})
    };
    let refuse = json!({"name": "読み直しを断らせる", "product": "kbp", "contains": "sync", "nth": 2,
                        "do": "rewrite_call", "args": {"set": {"--as": "<担当>"}}});
    let about =
        "置き換えと廃止の採用を、保存の前に止める。読み直しの名乗りを、断られる担当に替える";
    let unguarded = Unguarded::new(about)
        .fault(&[REPLACE], stop(REPLACE))
        .fault(&[RETIRE], stop(RETIRE))
        .fault(&[REREAD], refuse)
        .falls(KNOWLEDGE[0], column(&STAGES, &OLD, 0))
        .falls(KNOWLEDGE[1], column(&STAGES, &OLD, 1))
        .falls(DOCUMENTS[0], column(&PAGES, &UNREAD, 0));
    let draft = Scenario::draft("S3-search-current", &["IGK-9"], title).uses(&["wmh", "kbp"]);
    let proposals = ["案L", "案K", "案K2", "案N", "廃止の案"].into_iter();
    let draft = proposals.fold(draft, |draft, at| draft.allow(proposing(at)));
    // 2つ目の段では、読み直さない。
    let draft = [0, 2, 3, 4, 5, 6]
        .map(|at| PAGES[at].0)
        .iter()
        .fold(draft, |draft, at| collecting(draft, &[*at]));
    let draft = collecting(draft, &["登録"]).checks(&[KNOWLEDGE, DOCUMENTS].concat());
    vec![draft.unguarded(unguarded).steps(|t| {
        let story = &Story::new(t, true)?;
        t.mark("<担当>", Some(&story.stage.lead))?;
        let (call, seen) = knowledge(story)?;
        for (at, (name, seen)) in KNOWLEDGE.iter().zip(seen).enumerate() {
            t.check(name, &call, seen, column(&STAGES, &[], at));
        }
        let (call, seen) = documents(t, story)?;
        for (at, (name, seen)) in DOCUMENTS.iter().zip(seen).enumerate() {
            t.check(name, &call, seen, column(&PAGES, &[], at));
        }
        Ok(())
    })]
}

/// 最後の呼び出しと、見る所ごとの、段の値。
type Seen = (Call, [Value; 2]);

fn knowledge(story: &Story) -> Step<Seen> {
    let stage = &story.stage;
    let mut table = [json!({}), json!({})];
    let mut last = None;
    let mut look = |at: &str| {
        for (rows, more) in table.iter_mut().zip([None, Some("--all")]) {
            let words: Vec<&str> = ["search", "銅の"].into_iter().chain(more).collect();
            let label = format!("{at}（{}）", more.unwrap_or("普段"));
            let call = stage.agent.ask("kbp", &label, &words).run()?.succeeded()?;
            let mut items: Vec<Value> = found(&call.reply()?).cloned().collect();
            // 当たった所の選び方は、約束にない。
            items.iter_mut().for_each(|item| item["hit"] = Value::Null);
            rows[at] = json!(told(story, &items));
            last = Some(call);
        }
        Step::Ok(())
    };
    let l = stage.accepted(
        "Lを採用する",
        &stage.proposal("案L", &DRAFT.replace("架空の知識", "白銅の知識"))?,
    )?;
    story.name(&l, "L");
    let one = stage.proposal("案K", &DRAFT.replace("架空の知識", "赤銅の知識"))?;
    look(STAGES[0].0)?;
    let k = stage.accepted(STAGES[1].0, &one)?;
    story.name(&k, "K");
    look(STAGES[1].0)?;
    let two = stage.proposal(
        "案K2",
        &revised(&format!("{k}@1")).replace("直した知識", "青銅の知識"),
    )?;
    look(STAGES[2].0)?;
    stage.accepted(STAGES[3].0, &two)?;
    look(STAGES[3].0)?;
    let text = DRAFT.replace("架空の知識", "黄銅の知識");
    let later = stage.proposal(
        "案N",
        &text.replace("replaces: []", &format!("replaces: [{k}@2]")),
    )?;
    // 守りを外すと、返事がない。
    let reply = stage
        .accept(REPLACE, &later)?
        .unrefused()?
        .reply()
        .unwrap_or_default();
    if let Ok(n) = first(&reply, "knowledge") {
        story.name(&n, "N");
    }
    look(REPLACE)?;
    let gone = stage.proposal("廃止の案", &retired(&format!("{l}@1")))?;
    stage.accept(RETIRE, &gone)?.unrefused()?;
    look(RETIRE)?;
    Ok((last.ok_or("探していない")?, table))
}

fn documents(t: &Trial, story: &Story) -> Step<Seen> {
    let stage = &story.stage;
    let page = |color: &str| format!("# 架空の文書\n\n{color}鉄の話。\n");
    let (red, blue, black, green) = (page("赤"), page("青"), page("黒"), page("緑"));
    let shelf = &Shelf::lay(t.place, "公開集", &[("a.md", &red), ("b.md", &red)])?;
    let one = shelf.head()?;
    // 初めの設定では、10分たつまで先に読み直さない。すぐ読み直しに行き、待たずに答える設定を、別に置く。
    let config = t.place.read_file(&t.place.dir.join("config/kbp.toml"))?;
    let config = String::from_utf8_lossy(&config).into_owned();
    let hurried = config + "reread_interval_seconds = 0\nreread_wait_seconds = 0\n";
    t.plant("turn/待たない設定/kbp.toml", &hurried)?;
    let hurried = t.place.dir.join("turn/待たない設定");

    let mut table = [json!({}), json!({})];
    let mut last = None;
    let commits = RefCell::new(vec![(one.clone(), "一")]);
    let mut look = |at: &str, config: Option<&Path>| {
        let mut ask = stage
            .agent
            .ask("kbp", &format!("{at}（検索）"), &["search", "鉄の"]);
        if let Some(config) = config {
            ask = ask.env("KBP_CONFIG", config);
        }
        let call = ask.run()?.succeeded()?;
        let reply = call.reply()?;
        let tell = |item: &Value| {
            let on = item["ref"].as_str().unwrap_or_default();
            let name = FILES.iter().find(|one| on.ends_with(one.0));
            let (commits, text) = (commits.borrow(), item.to_string());
            let read = commits
                .iter()
                .find(|one| on.contains(&format!("@{}:", one.0)));
            let [name, read] =
                [name.map(|one| one.1), read.map(|one| one.1)].map(|one| one.unwrap_or(on));
            let color = "赤青黒緑"
                .chars()
                .filter(|one| text.contains(&format!("{one}鉄")));
            format!("{name}@{read}:{}", color.collect::<String>())
        };
        let mut items: Vec<String> = found(&reply).map(tell).collect();
        items.sort();
        table[0][at] = json!(items.join(" "));
        table[1][at] = json!(codes(&reply));
        last = Some(call);
        Step::Ok(())
    };
    stage.collect("登録", shelf, &[], rules(&[("**", &[])]))?;
    stage.sync(PAGES[0].0)?.succeeded()?;
    look(PAGES[0].0, None)?;
    let two = shelf.change(&[("a.md", Some(&blue)), ("b.md", None)])?;
    commits.borrow_mut().push((two, "二"));
    look(PAGES[1].0, Some(&hurried))?;
    // 守りを外すと、断られる。
    stage.sync(REREAD)?;
    look(REREAD, None)?;
    shelf.git(&["checkout", "--quiet", "-b", "other"])?;
    shelf.change(&[("c.md", Some(&black))])?;
    shelf.git(&["checkout", "--quiet", "main"])?;
    shelf.write(&[("d.md", Some(&green)), ("a.md", Some(&green))])?;
    stage.sync(PAGES[3].0)?.succeeded()?;
    look(PAGES[3].0, None)?;
    shelf.git(&["reset", "--quiet", "--hard", &one])?;
    stage.sync(PAGES[4].0)?.succeeded()?;
    look(PAGES[4].0, None)?;
    let [here, away] = [shelf.name, "見えない所"].map(|name| t.place.work().join(name));
    let hide =
        |from: &Path, to: &Path| fs::rename(from, to).map_err(|e| format!("動かせない: {e}"));
    hide(&here, &away)?;
    let call = stage.sync(PAGES[5].0)?.succeeded()?;
    // 知らせの文に、最後に読めた時刻が入る。
    let reply = call.reply()?;
    t.learn(
        reply["data"]["items"][0]["read_at"]
            .as_str()
            .ok_or("読めた時刻がない")?,
    );
    look(PAGES[5].0, None)?;
    hide(&away, &here)?;
    let ask = stage
        .person
        .ask("kbp", REMOVE, &["collection", "remove", shelf.name]);
    stage.change(ask.input(json!({})))?;
    look(REMOVE, None)?;
    Ok((last.ok_or("探していない")?, table))
}
