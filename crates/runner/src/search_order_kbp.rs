//! `search` の並び方と続き（S3、IGK-9、約束の `KBP-IO.md`「`search` の並び方と続き」）。
//!
//! 同じ語が本文だけに当たる設計文書、文書と資料、報告を、日時が逆の順（報告がいちばん新しい）になるように
//! 置く。題に当たる報告も1つ置く。Gitの文書の日時はコミットの日時なので、日時の違う取り込み元を2つ置く。
//! 台帳の資料とWMHの文書、報告は、作った時刻が日時になるので、間を空けて作る。
//!
//! 守りを外すと、まとめて並べる呼び出しの欄を知識に替え、2頁目からの `--after` を消す。

use std::collections::BTreeSet;
use std::thread::sleep;
use std::time::Duration;

use serde_json::{Value, json};

use crate::actor::list;
use crate::collections::{Shelf, collecting};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{first, sourcing};
use crate::trial::{Call, Step, Trial};
use crate::wmh_records::reported_as;

const WORD: &str = "瑠璃";
const LISTED: &str = "まとめて並べる";
const PAGES: [&str; 8] = [
    "頁一", "頁二", "頁三", "頁四", "頁五", "頁六", "頁七", "頁八",
];
/// 題に当たる報告の題。KBPの報告の題は、WMHが付ける題（作業の題と回数）。
const TITLED: &str = "瑠璃の報告の作業（1回目）";
/// 本文だけに当たるものの並び。設計文書、文書と資料、報告の順で、中は新しい順。
const ORDER: [&str; 7] = [
    "設計の二",
    "設計の一",
    "台帳の資料",
    "WMHの文書",
    "Gitの文書",
    "WMHの報告の作業（1回目）",
    "Gitの報告",
];
const CHECKS: [&str; 3] = [
    "本文だけに当たるものは、設計文書、文書と資料、報告の順で、中は新しい順",
    "題に当たる報告は、本文だけに当たる設計文書より先",
    "1件ずつ続けても、同じ順で、抜けも重なりもない",
];

/// 取り込み元の名前、コミットの日時、ファイル。
type Collection = (
    &'static str,
    &'static str,
    [(&'static str, &'static str); 2],
);
const COLLECTIONS: [Collection; 2] = [
    (
        "古い集",
        "2001-01-01T00:00:00Z",
        [
            ("docs/design/一.md", "# 設計の一\n\n瑠璃の話。\n"),
            ("docs/report/結果.md", "# Gitの報告\n\n瑠璃の話。\n"),
        ],
    ),
    (
        "新しい集",
        "2001-02-01T00:00:00Z",
        [
            ("docs/design/二.md", "# 設計の二\n\n瑠璃の話。\n"),
            ("docs/note.md", "# Gitの文書\n\n瑠璃の話。\n"),
        ],
    ),
];

pub fn scenario() -> Scenario {
    let title =
        "検索は、題に当たるものを先に、その中は設計文書、文書と資料、報告の順に並べ、続けても同じ";
    let knowledge = json!({"name": "並べる欄を替える", "product": "kbp", "op": "search",
                           "do": "rewrite_call", "args": {"set": {"--in": "knowledge"}}});
    // 中継の行は呼び出しの名前で絞られないので、初めの検索にだけ効くようにする。
    let again = json!({"name": "続きの位置を渡さない", "product": "kbp", "op": "search",
                       "contains": "--after", "times": "all",
                       "do": "rewrite_call", "args": {"remove": ["--after"]}});
    let unguarded = Unguarded::new("並べる呼び出しの欄を知識に替え、続きの位置を消す")
        .fault(&[LISTED], knowledge)
        .fault(&PAGES[1..], again)
        .falls(CHECKS[0], json!([]))
        .falls(CHECKS[1], Value::Null)
        .falls(CHECKS[2], json!([false, 1, true]));
    let draft = Scenario::draft("S3-search-order-kbp", &["IGK-9"], title).uses(&["wmh", "kbp"]);
    let draft = draft.allow(sourcing("台帳の資料"));
    let draft = collecting(draft, &["古い集", "新しい集", "読み直す"]);
    draft.checks(&CHECKS).unguarded(unguarded).steps(play)
}

fn titles(reply: &Value) -> Vec<String> {
    let items = list(&reply["data"]["documents"]["items"]);
    items
        .filter_map(|one| one["title"].as_str())
        .map(str::to_owned)
        .collect()
}

/// 題と本文を、日時の古い順に置く。
fn place(stage: &Stage) -> Step<()> {
    let rules = json!([{"pattern": "docs/design/**", "class": "design"},
                       {"pattern": "docs/report/**", "class": "report"},
                       {"pattern": "docs/**", "class": "document"}]);
    for (name, date, files) in COLLECTIONS {
        let shelf = Shelf::lay(stage.t.place, name, &files)?;
        shelf.redate(date)?;
        stage.collect(name, &shelf, &[], rules.clone())?;
    }
    let apart = || sleep(Duration::from_millis(1100));
    let ask = stage.person.ask("wmh", "WMHの文書", &["doc", "add"]);
    let input = json!({"title": "WMHの文書", "body": "瑠璃の話。", "state": "current"});
    first(&stage.change(ask.input(input))?, "doc")?;
    apart();
    let ask = stage.person.ask("kbp", "台帳の資料", &["source", "add"]);
    let input = json!({"class": "paper", "title": "台帳の資料", "summary": "瑠璃の要点",
                       "place": "架空の棚"});
    first(&stage.change(ask.input(input))?, "source")?;
    apart();
    // 失敗の報告は、受け入れなくても索引に入る。
    reported_as(stage, "甲", ["瑠璃の報告の作業", "架空の本文"], "failed")?;
    apart();
    reported_as(stage, "乙", ["WMHの報告の作業", "瑠璃の本文"], "failed")?;
    Ok(())
}

/// 1件ずつ、続きの位置をたどる。返すのは、題の並びと、まだ続きがあるか。
fn paged(t: &Trial, stage: &Stage) -> Step<(Vec<String>, bool)> {
    let (mut seen, mut after) = (Vec::new(), None::<String>);
    for label in PAGES {
        let mut words = vec!["search", WORD, "--in", "documents", "--limit", "1"];
        if let Some(after) = &after {
            words.extend(["--after", after]);
        }
        let reply = stage.person.ask("kbp", label, &words).run()?.reply()?;
        seen.extend(titles(&reply));
        after = reply["data"]["documents"]["next"]
            .as_str()
            .map(str::to_owned);
        match &after {
            // 参照の並びから作られていて、毎回変わる。
            Some(next) => t.learn(next),
            None => break,
        }
    }
    Ok((seen, after.is_some()))
}

fn play(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    place(&stage)?;
    stage.sync("読み直す")?.succeeded()?;
    let ask = stage
        .person
        .ask("kbp", LISTED, &["search", WORD, "--in", "documents"]);
    let call: Call = ask.run()?;
    let listed = titles(&call.reply()?);
    let body: Vec<&String> = listed.iter().filter(|one| *one != TITLED).collect();
    t.check(CHECKS[0], &call, json!(body), json!(ORDER));
    t.check(CHECKS[1], &call, json!(listed.first()), json!(TITLED));
    let (seen, more) = paged(t, &stage)?;
    let kinds: BTreeSet<&String> = seen.iter().collect();
    let same = json!([seen == listed, kinds.len(), more]);
    t.check(CHECKS[2], &call, same, json!([true, 8, false]));
    Ok(())
}
