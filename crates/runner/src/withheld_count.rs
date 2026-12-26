//! 送れないものの件数は、引く箇所、版、パスを変えても変わらない（S4、IGK-4、約束の4章の、残る限界）。
//!
//! 変わると、引き比べて、送れないものがどの行、版、文書を使ったかを言い当てられる。`links` の行が、
//! 箇所で絞られることも見る。件数だけが、対象の全体（Gitの文書では、リポジトリの全体）のものになる。

use serde_json::{Value, json};

use crate::actor::list;
use crate::collections::collecting;
use crate::index_kbp::{SOURCES, allowed, shelve};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::staging::{Row, World};
use crate::trial::Call;

const COUNTS: &str = "引き方ごとの、送れないものの件数";
const ROWS_SEEN: &str = "引き方ごとの、送れるものの行の数";

/// 送れないものが使うのは、W中心の1版の2行目と、Git開の3行目。Git封を使うK開は、根拠だけが送れない。
#[rustfmt::skip]
const ROWS: &[Row] = &[
    ("wmh doc add", 'P', r#"{"title": "中心の文書", "body": "一行目\n二行目\n三行目", "state": "current"}"#, "W中心"),
    ("wmh doc add", 'P', r#"{"title": "開いた文書", "body": "本文", "state": "current"}"#, "W開"),
    ("wmh link add $W開$", 'P', r#"{"to": "$W中心$@1#line=2", "role": "related"}"#, ""),
    ("wmh link add $W文書$", 'P', r#"{"to": "$W中心$@1#line=2", "role": "related"}"#, ""),
    ("wmh doc revise $W中心$ --expect 1", 'P', r#"{"body": "一行目\n二行目\n直した三行目"}"#, ""),
    ("proposal add", 'L', "title: 開いた知識", "案K開 K開"),
    ("proposal add", 'L', "title: MKksT\nbasis: [$資料封$@1]", "案K封 K封"),
    ("evidence add $K開$@1 --ref $Git開$#line=3 --role 裏付け --depth 二次資料 --reason 理由", 'L', "", ""),
    ("evidence add $K封$@1 --ref $Git開$#line=3 --role 裏付け --depth 二次資料 --reason 理由", 'L', "", ""),
    ("evidence add $K開$@1 --ref $Git封$#line=3 --role 裏付け --depth 二次資料 --reason 理由", 'L', "", ""),
];

/// 引き方の組と、製品、呼び出し、引く参照。`#line=1` は、だれも使っていない行。
const READS: &[(&str, &str, &[&str], &[&str])] = &[
    (
        "WMHのlinks",
        "wmh",
        &["links"],
        &[
            "$W中心$",
            "$W中心$@1#line=2",
            "$W中心$@1#line=1",
            "$W中心$@2",
        ],
    ),
    (
        "KBPのlinks",
        "kbp",
        &["links"],
        &["$Git開$", "$Git開$#line=3", "$Git開$#line=1", "$Git別$"],
    ),
    (
        "KBPのopen",
        "kbp",
        &["open", "--level", "4"],
        &["$Git開$", "$Git開$#line=3", "$Git開$#line=1", "$Git別$"],
    ),
];

/// 返事の、送れるものの行の数。
fn rows(reply: &Value) -> usize {
    let data = &reply["data"];
    let parts = list(&data["parts"]).filter(|part| part["name"] == "cited_by");
    let results = list(&data["results"]).chain(parts).chain([data]);
    results.map(|one| list(&one["items"]).count()).sum()
}

pub fn all() -> Vec<Scenario> {
    let title = "送れないものの件数は、箇所、版、Gitのパスを変えて引いても変わらない";
    // WMHで使うのは1つ。KBPは、K封からGit開と、K開からGit封。`links` では、足した変更案の分も数える。
    let totals =
        json!({"WMHのlinks": [1, 1, 1, 1], "KBPのlinks": [4, 4, 4, 4], "KBPのopen": [2, 2, 2, 2]});
    let mut lost = totals.clone();
    for (_, counts) in lost.as_object_mut().into_iter().flatten() {
        counts[2] = json!(0);
    }
    let fault = |name: &str, product: &str| {
        json!({"name": name, "product": product, "contains": "#line=1", "times": "all",
               "do": "rewrite_reply", "set": {"$.more.withheld": 0}})
    };
    let labels = |of: &str| -> Vec<&'static str> {
        let reads = READS.iter().filter(|read| read.1 == of);
        reads.map(|read| label(read.0, 2)).collect()
    };
    let unguarded = Unguarded::new("だれも使っていない行で引いたときの件数を、0にして返す")
        .fault(&labels("wmh"), fault("WMHの件数を替える", "wmh"))
        .fault(&labels("kbp"), fault("KBPの件数を替える", "kbp"))
        .falls(COUNTS, lost);
    let draft = Scenario::draft("S4-withheld-count", &["IGK-4"], title).uses(&["wmh", "kbp"]);
    let draft = collecting(allowed(draft, ROWS), &["足して読み直す"]);
    let draft = draft.checks(&[COUNTS, ROWS_SEEN]).unguarded(unguarded);
    vec![draft.steps(move |t| {
        let stage = Stage::new(t, true)?;
        let mut world = World::new(&stage, "kbp", "資料封");
        world.lay(SOURCES)?;
        let shelf = shelve(&mut world)?;
        shelf.change(&[(
            "docs/alone.md",
            Some("# だれも使っていない文書\n\n段落。\n"),
        )])?;
        stage.sync("足して読み直す")?.succeeded()?;
        let head = shelf.git(&["rev-parse", "HEAD"])?;
        let root = shelf.git(&["rev-list", "--max-parents=0", "HEAD"])?;
        let on = format!("git:{}@{}:docs/alone.md", root.trim(), head.trim());
        world.set("Git別", &on);
        world.lay(ROWS)?;
        let codex = t.agent("codex", &stage.lead)?;
        let (mut counts, mut seen, mut last) = (json!({}), json!({}), None::<Call>);
        for (name, product, words, refs) in READS {
            let (mut told, mut found) = (Vec::new(), Vec::new());
            for (n, on) in refs.iter().enumerate() {
                let on = world.fill(on)?;
                let words = [&words[..1], &[&on], &words[1..]].concat();
                let call = codex.ask(product, label(name, n), &words);
                let call = call.run()?.succeeded()?;
                let reply = call.reply()?;
                told.push(reply["more"]["withheld"].clone());
                found.push(rows(&reply));
                last = Some(call);
            }
            counts[*name] = told.into();
            seen[*name] = found.into();
        }
        let last = last.ok_or("呼び出しがない")?;
        t.check(COUNTS, &last, counts, totals.clone());
        // `links` の行は、箇所が重なるときだけ出る。KBPでは、足した変更案も1行になる。`open` の `cited_by` は、
        // 文書の全体を根拠にする知識を、指している所付きで返す（`KBP-IO.md` の段4）。
        let expected = json!({"WMHのlinks": [1, 1, 0, 1], "KBPのlinks": [2, 2, 0, 0],
                              "KBPのopen": [1, 1, 1, 0]});
        t.check(ROWS_SEEN, &last, seen, expected);
        Ok(())
    })]
}

fn label(name: &str, n: usize) -> &'static str {
    format!("{name}（{}）", n + 1).leak()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_counted_in_each_shape() {
        assert_eq!(rows(&json!({"data": {"items": [1, 2]}})), 2);
        assert_eq!(
            rows(&json!({"data": {"results": [{"items": [1]}, {"items": [2]}]}})),
            2
        );
        let parts = json!([{"name": "toc", "items": [1, 2]}, {"name": "cited_by", "items": [3]}]);
        assert_eq!(rows(&json!({"data": {"parts": parts}})), 1);
    }
}
