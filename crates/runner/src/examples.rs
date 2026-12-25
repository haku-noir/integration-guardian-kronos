//! 照合例のある知識が、語の変更で出なくなる採用が止まるか（S3、IGK-9、IGK-3、IGK-4、`KBP-IO.md` の5章）。
//!
//! 照合例（`example`）と語の変更案（`words`）は、約束の一覧にない。書き方は、KBPの設計（`docs/detail.md` の
//! 5章）から読んだ。採用が `blocked` で止まることと、送れない例の文が出ないことは、約束の例にある。
//!
//! 守りを外すと、見える例が、ほかの語のものに替わる。送れない例のある採用は、読む相手が替わる。

use serde_json::{Value, json};

use crate::actor::{Agent, list};
use crate::adoption::DRAFT;
use crate::plan::{Allowed, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{answer, first, proposing, sourcing};
use crate::trial::{Call, Step, Trial};

/// 見える例、送れない例、送り直しを見る例の文。
const SHOWN: &str = "秘色の架空の作業";
const SEALED: &str = "天青の琥珀鯨ノ鑰";
const AGAIN: &str = "青磁の架空の作業";
/// 守りを外したときの、見える例の文。外す語がないので、採用が止まらない。
const HARMLESS: &str = "青磁の別の作業";
/// 照合に使う同義語。どれも、知識の対象の語「青磁」に結ぶ。
const WORDS: [&str; 4] = ["秘色", "天青", "せいじ", "セイジ"];

const DROP: &str = "例のある語を外す";
const DROP_SEALED: &str = "送れない例のある語を外す";
const ADD: &str = "同義語を足す";
const MOVE: &str = "同義語を付け替える";
/// 呼び出しの名前、守りありと、守りを外したときの結果。結果は、答えと、知識が照合に出る同義語。
#[rustfmt::skip]
const ROWS: [(&str, &str, &str); 4] = [
    (DROP, "blocked | 秘色 天青", "ok | 天青"),
    (DROP_SEALED, "blocked | 秘色 天青", "blocked | 天青"),
    (ADD, "ok | 秘色 天青 せいじ", "ok | 天青 せいじ"),
    (MOVE, "ok | 秘色 天青 セイジ", "ok | 天青 セイジ"),
];
const EXAMPLES: [&str; 4] = [
    "例を足す",
    "送れない例を足す",
    "送り直す例を足す",
    "例を送り直す",
];
const CHECKS: [&str; 4] = [
    "採用ごとの結果",
    "送れない例の文が出た返事",
    "送り直した返事が、最初と同じ",
    "残った例と、語を足す案の判断",
];

pub fn all() -> Vec<Scenario> {
    let title = "照合例のある語を外す採用が止まり、送れない例の文は出ず、送り直しは一度だけ残る";
    let drop = |name: &str, on: &str| json!({"name": name, "product": "kbp", "contains": on, "do": "drop_reply"});
    let harmless = json!({"name": "例の文を替える", "product": "kbp", "contains": SHOWN,
                          "do": "rewrite_call", "args": {"set": {"--show": HARMLESS}}});
    let reader = json!({"name": "読む相手を替える", "product": "kbp", "op": "proposal accept",
                        "contains": format!("{DROP_SEALED}.json"), "do": "rewrite_call",
                        "env": {"set": {"KBP_FOR": "ai:claude"}, "remove": ["KBP_AI"]}});
    let about = "見える例を、外す語のないものに替える。送れない例のある採用で、読む相手を送れるプロバイダに替える";
    let unguarded = Unguarded::new(about)
        .fault(&[EXAMPLES[0]], harmless)
        .fault(&[DROP_SEALED], reader)
        .falls(
            CHECKS[0],
            ROWS.iter()
                .map(|row| (row.0, json!(row.2)))
                .collect::<Value>(),
        )
        .falls(CHECKS[1], json!([DROP_SEALED]))
        .falls(CHECKS[3], json!([[SEALED, HARMLESS, AGAIN], ["accepted"]]));
    let draft = Scenario::draft("S3-examples-kbp", &["IGK-3", "IGK-4", "IGK-9"], title);
    let draft = draft.uses(&["wmh", "kbp"]).allow(sourcing("送れない資料"));
    let proposals = [
        "知識",
        "秘色を外す案",
        "天青を外す案",
        "せいじを足す案",
        "付け替える案",
    ];
    let draft = proposals
        .into_iter()
        .fold(draft, |draft, at| draft.allow(proposing(at)));
    let reason = "KBPだけが持つ操作（example add）で、約束の一覧にない";
    let draft = EXAMPLES.into_iter().fold(draft, |draft, at| {
        draft.allow(Allowed {
            reason,
            ..proposing(at)
        })
    });
    let draft = draft
        .fault(&[EXAMPLES[2]], drop("例の返事を捨てる", AGAIN))
        .fault(&[ADD], drop("採用の返事を捨てる", &format!("{ADD}.json")));
    vec![draft.checks(&CHECKS).unguarded(unguarded).steps(play)]
}

/// 語の変更案。
fn words(add: &[&str], remove: &[&str]) -> String {
    let line = json!({"topic": "青磁", "add": add, "remove": remove});
    format!("---\naction: words\nabout: 語の要点\nreason: 架空の訳\nwords:\n  - {line}\n---\n")
}

fn play(t: &Trial) -> Step<()> {
    let stage = &Stage::new(t, true)?;
    let add = stage.person.ask("wmh", "別の担当を足す", &["actor", "add"]);
    let other = first(
        &stage.change(add.input(json!({"name": "別の担当", "kind": "agent"})))?,
        "actor",
    )?;
    let (other, codex) = (t.agent("claude", &other)?, t.agent("codex", &other)?);
    let draft = DRAFT.replace("[架空]", "[青磁]").replace(
        "show: []",
        "words:\n  - {\"topic\": \"青磁\", \"add\": [\"秘色\", \"天青\"]}\nshow: []",
    );
    let known = &stage.accepted("知識の採用", &stage.proposal("知識", &draft)?)?;
    // 例があると、変更案を出すときに断られるので、先に出しておく。
    let one = stage.proposal("秘色を外す案", &words(&[], &["秘色"]))?;
    let two = stage.proposal("天青を外す案", &words(&[], &["天青"]))?;
    let example = |agent: &Agent, label: &str, text: &str, op: &str| {
        let on = format!("{known}@1");
        let words = [
            "example",
            "add",
            &on,
            "--show",
            text,
            "--reason",
            "架空の訳",
        ];
        agent.ask("kbp", label, &words).op(op).run()
    };
    example(&stage.agent, EXAMPLES[0], SHOWN, &t.id())?.succeeded()?;
    // 送れない資料を読んだ会話で書いた例は、`codex` に送れない。
    let paper = stage.paper("送れない資料", "架空の資料", "架空の要点", &["codex"])?;
    let reader = t.agent("claude", &stage.lead)?;
    reader
        .ask("kbp", "送れない資料を読む", &["show", &paper])
        .run()?
        .succeeded()?;
    example(&reader, EXAMPLES[1], SEALED, &t.id())?.succeeded()?;
    let op = t.id();
    let kept = example(&stage.agent, EXAMPLES[2], AGAIN, &op)?.real_reply()?;
    let again = example(&stage.agent, EXAMPLES[3], AGAIN, &op)?.reply()?;
    let mut same = vec![again == kept];

    let accept = |agent: &Agent, label: &str, (on, rev): &(String, String), op: &str| {
        let words = ["proposal", "accept", &format!("{on}@1"), "--expect", rev];
        agent
            .ask("kbp", label, &words)
            .op(op)
            .input(json!({}))
            .run()
    };
    let (mut table, mut leaks) = (json!({}), Vec::new());
    let mut look = |label: &'static str, call: &Call| {
        let mut there = Vec::new();
        for word in WORDS {
            let ask = stage
                .agent
                .ask("kbp", &format!("{label}（{word}）"), &["match"]);
            let found = ask.input(json!({"title": format!("{word}の道具")})).run()?;
            let found = found.succeeded()?.reply()?["data"]["items"].clone();
            let on = |item: &Value| item["ref"].as_str().is_some_and(|on| on.starts_with(known));
            there.extend(list(&found).any(on).then_some(word));
        }
        let told = answer(&call.real_reply()?);
        table[label] = json!(format!(
            "{} | {}",
            told.as_str().unwrap_or("読めない"),
            there.join(" ")
        ));
        if call.text().contains("琥珀鯨") {
            leaks.push(label);
        }
        Step::Ok(())
    };
    look(DROP, &accept(&other, DROP, &one, &t.id())?)?;
    look(DROP_SEALED, &accept(&codex, DROP_SEALED, &two, &t.id())?)?;
    let three = stage.proposal("せいじを足す案", &words(&["せいじ"], &[]))?;
    let op = t.id();
    let added = accept(&other, ADD, &three, &op)?;
    let again = accept(&other, "同義語を送り直す", &three, &op)?.reply()?;
    same.push(again == added.real_reply()?);
    look(ADD, &added)?;
    let four = stage.proposal("付け替える案", &words(&["セイジ"], &["せいじ"]))?;
    let call = accept(&other, MOVE, &four, &t.id())?;
    look(MOVE, &call)?;

    let item = &stage.person.opened("kbp", "終わり", "show", &[known])?[0];
    let mut texts: Vec<&str> = list(&item["detail"]["examples"])
        .filter_map(|one| one["text"].as_str())
        .collect();
    texts.sort();
    let ask = stage
        .person
        .ask("kbp", "足した案を読む", &["proposal", "show", &three.0]);
    let decided = ask.run()?.whole()?["data"]["decisions"].clone();
    let decided: Vec<&Value> = list(&decided).map(|one| &one["result"]).collect();
    let kept: Value = ROWS.iter().map(|row| (row.0, json!(row.1))).collect();
    t.check(CHECKS[0], &call, table, kept);
    t.check(CHECKS[1], &call, leaks, json!([]));
    t.check(CHECKS[2], &call, same, json!([true, true]));
    t.check(
        CHECKS[3],
        &call,
        json!([texts, decided]),
        json!([[SEALED, SHOWN, AGAIN], ["accepted"]]),
    );
    Ok(())
}
