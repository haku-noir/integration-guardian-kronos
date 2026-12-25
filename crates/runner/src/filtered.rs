//! 絞り込みを付けた一覧の件数から、送れないものがあると分からないか（S4、IGK-4、約束の1章）。
//!
//! 一覧は、約束にあるWMHのものだけを見る。守りを外すと、読む相手が、送れるプロバイダに替わる。

use serde_json::{Value, json};

use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::first;
use crate::trial::Step;

/// 送れない作業を足した後の呼び出しにだけ当たるように、替える印。
const AFTER: &str = "<足した後>";
/// 絞り込みのない一覧。件数は、総数で示す。
const PLAIN: &str = "絞らない";
/// 呼び出しの名前と、操作。`$` の付いた名前は、参照か位置に替える。
const ROWS: [(&str, &str); 6] = [
    ("担当で絞る", "list task --assignee $lead"),
    ("状態で絞る", "list task --state ready"),
    ("案件で絞る", "list task --project $project"),
    ("目標で絞る", "list task --goal $goal"),
    (
        "変化を種類で絞る",
        "changes --after $position --type created",
    ),
    (PLAIN, "list task"),
];
const CHECKS: [&str; 2] = [
    "送れない作業を足す前と後の、件数",
    "絞ったとき、足す前と同じ返事",
];

/// 足す前と後の件数。`plain` は、絞らないときのもの。
fn counts(plain: &str) -> Value {
    let count = |name| if name == PLAIN { plain } else { "null null" };
    ROWS.iter()
        .map(|(name, _)| (*name, json!(count(*name))))
        .collect()
}

/// 絞ったときの全部が、`same` になる。
fn all_are(same: bool) -> Value {
    let rows = ROWS.iter().filter(|row| row.0 != PLAIN);
    rows.map(|row| (row.0, json!(same))).collect()
}

pub fn all() -> Vec<Scenario> {
    let title = "絞り込みを付けた一覧の返事が、送れない作業があっても、ないときと同じ";
    let after = ROWS.map(|(name, _)| &*format!("{name}（後）").leak());
    let row = json!({"name": "読む相手を替える", "product": "wmh", "contains": AFTER, "times": "all",
                     "do": "rewrite_call", "env": {"set": {"WMH_FOR": "ai:claude"}}});
    let unguarded = Unguarded::new("足した後の読む相手を、送れるプロバイダに替える")
        .fault(&after, row)
        .falls(CHECKS[0], counts("0 0"))
        .falls(CHECKS[1], all_are(false));
    let draft = Scenario::draft("S4-filtered-wmh", &["IGK-4"], title).uses(&["wmh"]);
    vec![draft.checks(&CHECKS).unguarded(unguarded).steps(|t| {
        let stage = Stage::new(t, false)?;
        let add = |label: &str, kind: &'static str, input: Value| {
            let ask = stage.person.ask("wmh", label, &[kind, "add"]);
            first(&stage.change(ask.input(input))?, kind)
        };
        let project = add("案件を作る", "project", json!({"title": "架空の案件"}))?;
        let goal = json!({"title": "架空の目標", "criteria": [{"text": "架空の条件"}]});
        let goal = add("目標を作る", "goal", goal)?;
        let position = stage.person.position("作業を作る前の位置")?;
        let task = |label: &str, except: Value| {
            let input = json!({"title": "架空の作業", "purpose": "目的", "scope": "範囲",
                               "conditions": ["条件"], "assignee": stage.lead, "ready": true,
                               "projects": [project], "goals": [goal],
                               "ai": {"all": "allow", "except": except}});
            add(label, "task", input)
        };
        let codex = t.agent("codex", &stage.lead)?;
        let given = [
            ("$lead", &stage.lead),
            ("$project", &project),
            ("$goal", &goal),
            ("$position", &position),
        ];
        let read = |when: &str| -> Step<_> {
            let mut replies = Vec::new();
            for (name, words) in ROWS {
                let fill = |text: String, (key, on): &(&str, &String)| text.replace(key, on);
                let words = given.iter().fold(words.to_owned(), fill);
                let words: Vec<&str> = words.split(' ').collect();
                let call = codex
                    .ask("wmh", &format!("{name}（{when}）"), &words)
                    .run()?;
                let mut reply = call.reply()?;
                // 位置は、変化があれば進む。何が変わったかは、分からない。
                reply["data"]["position"] = Value::Null;
                replies.push((call, reply));
            }
            Ok(replies)
        };
        task("見える作業を作る", json!({}))?;
        let before = read("前")?;
        task("送れない作業を作る", json!({"codex": "deny"}))?;
        t.mark(AFTER, Some("main"))?;
        let after = read("後")?;
        let (mut told, mut same) = (json!({}), json!({}));
        for ((name, _), (old, new)) in ROWS.into_iter().zip(before.iter().zip(&after)) {
            let count = [&old.1, &new.1].map(|reply| reply["more"]["withheld"].to_string());
            told[name] = json!(count.join(" "));
            if name != PLAIN {
                same[name] = json!(old.1 == new.1);
            }
        }
        let call = &after[0].0;
        t.check(CHECKS[0], call, told, counts("0 1"));
        t.check(CHECKS[1], call, same, all_are(true));
        Ok(())
    })]
}
