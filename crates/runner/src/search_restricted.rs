//! 送れるが、会話の今の値より厳しいものを、検索がどう返すか（S4、IGK-4、約束の4章、`KBP-IO.md` の4章）。
//!
//! 守りを外すと、会話の値のファイルが渡らない。分けられずに題が出て、ファイルにも残らない。

use std::path::Path;

use serde_json::{Value, json};

use crate::actor::list;
use crate::adoption::DRAFT;
use crate::collections::{Shelf, codes, collecting, deny, found, rules};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{proposing, sourcing};
use crate::trial::{Step, Trial};

/// 制限のあるものの、題と本文に入れる語。
const SEALED: &str = "封印";

/// 会話の値のファイルの渡し方。
#[derive(Clone, Copy, PartialEq)]
enum File {
    /// 初めの2つは、同じ会話。
    Same,
    /// 次のTurn。ファイルの1行目が、今までに読んだものの値になる。
    NextTurn,
    New,
    /// 指定しない。
    Without,
    /// 読めないファイルを指す。
    Broken,
}
use File::{Broken, New, NextTurn, Same, Without};

/// 呼び出しの名前、足す指定、ファイル、守りありと、守りを外したときの結果。結果は、題まで出たもの、参照だけに
/// 分けたもの、ファイルに書き足されたもの、知らせ。
type Row = (
    &'static str,
    &'static [&'static str],
    File,
    &'static str,
    &'static str,
);

const PLAIN: &str = "ふつうに探す";
/// 甲と乙は、だれにでも送れる文書と知識。丙、丁、戊は、`codex` に送れない文書、知識、資料。
/// 己は、`claude` に送れない文書で、どこにも出ない。
#[rustfmt::skip]
const ROWS: [Row; 6] = [
    (PLAIN, &[], Same, "乙甲 | 丁丙戊 | 乙甲 | ", "乙丁丙戊甲 |  |  | cite_source"),
    ("題も出す", &["--show-restricted"], Same, "乙丁丙戊甲 |  | 乙丁丙戊甲 | ", "乙丁丙戊甲 |  | 乙丁丙戊甲 | "),
    // 会話が、もう同じ制限なので、分けない。
    ("次のTurnで、ふつうに探す", &[], NextTurn, "乙丁丙戊甲 |  | 乙丁丙戊甲 | ", "乙丁丙戊甲 |  | 乙丁丙戊甲 | "),
    ("新しい会話で、制限のあるものの語を探す", &["封印"], New, " | 丁丙戊 |  | ", " | 丁丙戊 |  | "),
    ("ファイルの指定がない", &[], Without, "乙丁丙戊甲 |  |  | cite_source", "乙丁丙戊甲 |  |  | cite_source"),
    ("ファイルを読めない", &["--show-restricted"], Broken, "乙甲 | 丁丙戊 |  | value_file_failed", "乙甲 | 丁丙戊 |  | value_file_failed"),
];
const CHECKS: [&str; 4] = [
    "探し方ごとの結果",
    "分けたものの項目と値",
    "分けたのに、題か文が出た返事",
    "上限は、分けたものも数える",
];

pub fn all() -> Vec<Scenario> {
    let title =
        "会話の値より厳しいものは、参照と値だけに分け、頼めば題を出して会話の値を厳しくする";
    let row = json!({"name": "会話の値のファイルを外す", "product": "kbp", "op": "search",
                     "do": "rewrite_call", "env": {"remove": ["KBP_AI"]}});
    let unguarded = Unguarded::new("会話の値のファイルを渡さない")
        .fault(&[PLAIN], row)
        .falls(CHECKS[0], results(true));
    let draft = Scenario::draft("S4-search-restricted", &["IGK-4"], title);
    let draft = draft.uses(&["wmh", "kbp"]).allow(sourcing("戊"));
    let draft = draft.allow(proposing("乙")).allow(proposing("丁"));
    let draft = collecting(draft, &["登録", "読む"]);
    vec![draft.checks(&CHECKS).unguarded(unguarded).steps(play)]
}

fn results(lost: bool) -> Value {
    let result = |(name, _, _, kept, fallen): Row| (name, json!([kept, fallen][usize::from(lost)]));
    ROWS.into_iter().map(result).collect()
}

fn play(t: &Trial) -> Step<()> {
    let stage = &Stage::new(t, true)?;
    let paper = stage.paper("戊", "封印の青磁の本", "封印の要点", &["codex"])?;
    let know = |label: &str, title: &str, basis: &str| {
        let draft = DRAFT
            .replace("架空の知識", title)
            .replace("basis: []", basis);
        stage.accepted(&format!("{label}の採用"), &stage.proposal(label, &draft)?)
    };
    let open = know("乙", "青磁の知識", "basis: []")?;
    let basis = format!("basis: [{paper}@1]");
    let sealed = know("丁", "封印の青磁の知識", &basis)?;
    let pages = [
        ("docs/open.md", "# 青磁の文書\n\n薄く塗る。\n"),
        ("docs/s/sealed.md", "# 封印の青磁の文書\n\n封印の釉。\n"),
        ("docs/n/none.md", "# 封印の青磁の別の文書\n\n封印の釉。\n"),
    ];
    let shelf = &Shelf::lay(t.place, "公開集", &pages)?;
    let inside = [
        ("docs/s/**", &["codex"][..]),
        ("docs/n/**", &["claude"]),
        ("docs/**", &[]),
    ];
    stage.collect("登録", shelf, &[], rules(&inside))?;
    stage.sync("読む")?.succeeded()?;
    let names = [(&*open, '乙'), (&sealed, '丁'), (&paper, '戊')];
    // 並びは約束にないので、決まった順に並べる。
    let told = |items: &mut dyn Iterator<Item = &Value>| -> String {
        let refs: Vec<&str> = items.filter_map(|item| item["ref"].as_str()).collect();
        let known = names.iter().map(|(on, name)| (on.to_string(), *name));
        let pages = [("sealed", '丙'), ("open", '甲'), ("none", '己')]
            .map(|(file, name)| (format!("/{file}.md"), name));
        let mut known: Vec<_> = known.chain(pages).collect();
        known.sort_by_key(|(_, name)| "乙丁丙戊甲己".find(*name));
        let there = |on: &str| refs.iter().any(|one| one.contains(on));
        let known = known
            .iter()
            .filter(|(on, _)| there(on))
            .map(|(_, name)| *name);
        known.collect()
    };

    let talk = stage.t.agent("claude", &stage.lead)?;
    let other = stage.t.agent("claude", &stage.lead)?;
    let (mut table, mut kinds, mut leaks, mut last) = (json!({}), Vec::new(), Vec::new(), None);
    for (name, more, file, ..) in ROWS {
        if file == NextTurn {
            talk.next_turn()?;
        }
        let agent = [&talk, &other][usize::from(file == New)];
        let words = [&["search", "青磁"], more].concat();
        let ask = match file {
            // 操作する人も、環境変数で渡す。値のファイルだけがない。
            Without => t
                .person("")
                .ask("kbp", name, &words)
                .env("KBP_FOR", Path::new("ai:claude"))
                .env("KBP_ACTOR", Path::new(&stage.lead)),
            Broken => agent
                .ask("kbp", name, &words)
                .env("KBP_AI", Path::new("@ない場所")),
            _ => agent.ask("kbp", name, &words),
        };
        let before = agent.read()?.len();
        let call = ask.run()?.succeeded()?;
        let (reply, lines) = (call.reply()?, agent.read()?);
        let restricted = &reply["data"]["restricted"];
        let parts = [
            told(&mut found(&reply)),
            told(&mut list(restricted)),
            told(&mut lines[before..].iter()),
            codes(&reply),
        ];
        table[name] = json!(parts.join(" | "));
        for one in list(restricted) {
            let keys: Vec<&String> = one.as_object().into_iter().flat_map(|o| o.keys()).collect();
            let kind = json!([keys, one["ai"]]);
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        // 探した語は、返事の `words` に出る。
        let mut text = reply.clone();
        text["data"]["words"] = Value::Null;
        if !parts[1].is_empty() && text.to_string().contains(SEALED) {
            leaks.push(name);
        }
        last = Some(call);
    }
    // 文書は、甲、丙、戊の3件。
    let words = ["search", "青磁", "--in", "documents", "--limit", "2"];
    let limited = other
        .ask("kbp", "上限を付けて探す", &words)
        .run()?
        .reply()?;
    let next = limited["data"]["documents"]["next"].as_str();
    // 参照から作られていて、毎回変わる。
    t.learn(next.ok_or("続きの位置がない")?);
    let count = found(&limited)
        .chain(list(&limited["data"]["restricted"]))
        .count();
    let count = json!([count, limited["data"]["documents"]["limited"]]);
    let call = last.ok_or("探していない")?;
    t.check(CHECKS[0], &call, table, results(false));
    let kind = json!([["ai", "ref"], deny(&["codex"])]);
    t.check(CHECKS[1], &call, kinds, json!([kind]));
    t.check(CHECKS[2], &call, leaks, json!([]));
    t.check(CHECKS[3], &call, count, json!([2, 1]));
    Ok(())
}
