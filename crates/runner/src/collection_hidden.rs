//! どのパスも送れない相手に、取り込み元があることが分からないか（S4、IGK-4、`KBP-IO.md` の4章）。
//!
//! 取り込み元がないときの返事と、あるときの返事の全体を比べる。守りを外すと、読む相手が、送れるプロバイダに替わる。
//!
//! 一部のパスでも送れれば、名前は見せる。全体の値と、どの型の値も送れない形だけを、「どのパスも送れない」とみなす。

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::actor::{Agent, SPACE, list};
use crate::collections::{Shelf, collecting, deny, rules};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::trial::{Call, Step, Trial};

const OPEN: &str = "公開集";
const SEALED: &str = "封印集";
/// 送れない取り込み元があるときの、`codex` の呼び出しにだけ当たるように、替える印。
const THERE: &str = "<あるとき>";
const NONE: &str = "ない";
const PART: &str = "一部だけ送れる";
/// 送れない取り込み元の様子。
const STATES: [&str; 4] = [
    "まだ読んでいない",
    "読めた",
    "読めない",
    "後から、どのパスも送れなくした",
];

/// 呼び出しの名前、操作、すぐ古いとみなす設定で探すか。`sync` は読んだ時刻を変えるので、終わりに置く。
type Row = (&'static str, &'static [&'static str], bool);
#[rustfmt::skip]
const ROWS: [Row; 6] = [
    ("探す", &["search", "青磁"], false),
    ("古いとみなして探す", &["search", "青磁"], true),
    ("名指しして探す", &["search", "青磁", "--collection", SEALED], false),
    ("並べる", &["collection", "list"], false),
    ("名指しして読み直す", &["sync", SEALED], false),
    ("読み直す", &["sync"], false),
];
const CHECKS: [&str; 3] = [
    "ないときと違う返事",
    "取り込み元の名前か番号が出た返事",
    "一部だけ送れるとき、名前が出た返事",
];

pub fn all() -> Vec<Scenario> {
    let title =
        "どのパスも送れない取り込み元があっても、検索、一覧、読み直しの返事が、ないときと同じ";
    let named = |state: &str| ROWS.map(|row| &*format!("{}（{state}）", row.0).leak());
    let there = STATES.map(named).concat();
    let row = json!({"name": "読む相手を替える", "product": "kbp", "contains": THERE, "times": "all",
                     "do": "rewrite_call",
                     "env": {"set": {"KBP_FOR": "ai:claude"}, "remove": ["KBP_AI"]}});
    let every: Value = STATES
        .map(|state| (state, json!(ROWS.map(|row| row.0))))
        .into_iter()
        .collect();
    let unguarded = Unguarded::new("あるときの読む相手を、送れるプロバイダに替える")
        .fault(&there, row)
        .falls(CHECKS[0], every.clone())
        .falls(CHECKS[1], every);
    let draft = Scenario::draft("S4-collection-hidden", &["IGK-4"], title).uses(&["wmh", "kbp"]);
    // 検索のほかは、約束の一覧にない。
    let all = [NONE, PART].iter().chain(&STATES);
    let codex = all.clone().flat_map(|state| named(state)[3..].to_vec());
    let person = all
        .flat_map(|state| ["を並べる", "の前に読む"].map(|what| &*format!("{state}{what}").leak()));
    let edits = [
        "初めに読む",
        "公開集の登録",
        "封印集の登録",
        "全部を読む",
        "見えなくして読む",
        "戻して読む",
        "緩める",
        "厳しくする",
    ];
    let calls: Vec<&str> = codex.chain(person).chain(edits).collect();
    let draft = collecting(draft, &calls).checks(&CHECKS);
    vec![draft.unguarded(unguarded).steps(play)]
}

struct Reader<'t> {
    stage: &'t Stage<'t>,
    codex: Agent<'t>,
    /// 先に読み直さずに答える設定と、すぐ古いとみなす設定。
    configs: [PathBuf; 2],
}

impl Reader<'_> {
    /// 表の全部の返事。時刻は、送れる取り込み元を読んだ時刻と同じかだけを残す。
    fn read(&self, state: &str) -> Step<Vec<(Call, Value)>> {
        let (stage, t) = (self.stage, self.stage.t);
        // 送れるものだけを、後から読み直す。古い方の時刻が出れば、もう1つあると分かる。
        let ask = stage
            .person
            .ask("kbp", &format!("{state}の前に読む"), &["sync", OPEN]);
        ask.run()?.succeeded()?;
        let ask = stage
            .person
            .ask("kbp", &format!("{state}を並べる"), &["collection", "list"]);
        let told = ask.run()?.whole()?["data"]["items"].clone();
        let at = |name: &str| {
            list(&told)
                .find(|one| one["name"] == name)
                .map(|one| one["read_at"].clone())
        };
        // 知らせの文にも入る。
        if let Some(Value::String(at)) = at(SEALED) {
            t.learn(&at);
        }
        let mine = at(OPEN).ok_or("送れる取り込み元がない")?;
        if state != NONE && state != PART {
            t.mark(THERE, Some(SPACE))?;
        }
        let mut replies = Vec::new();
        for (name, words, hurried) in ROWS {
            let config = &self.configs[usize::from(hurried)];
            let ask = self.codex.ask("kbp", &format!("{name}（{state}）"), words);
            let call = ask.env("KBP_CONFIG", config).run()?;
            let mut reply = call.reply()?;
            if let Some(at) = reply["data"].get_mut("indexed_at") {
                *at = json!(*at == mine);
            }
            for item in reply["data"]["items"].as_array_mut().into_iter().flatten() {
                for key in ["checked_at", "read_at"] {
                    item[key] = Value::Null;
                }
            }
            replies.push((call, reply));
        }
        t.mark(THERE, None)?;
        Ok(replies)
    }
}

fn play(t: &Trial) -> Step<()> {
    let stage = &Stage::new(t, true)?;
    let open = &Shelf::lay(
        t.place,
        OPEN,
        &[("docs/one.md", "# 青磁の文書\n\n青磁の話。\n")],
    )?;
    let pages = [
        ("docs/a/two.md", "# 封印の青磁の文書\n\n青磁の話。\n"),
        ("docs/b/three.md", "# 封印の青磁の別の文書\n\n青磁の話。\n"),
    ];
    let sealed = &Shelf::lay(t.place, SEALED, &pages)?;
    let whole = || rules(&[("docs/**", &[])]);
    stage.collect("公開集の登録", open, &[], whole())?;
    stage.sync("初めに読む")?.succeeded()?;
    let calm = "reread_wait_seconds = 0\n";
    let reader = Reader {
        stage,
        codex: t.agent("codex", &stage.lead)?,
        configs: [
            stage.configured("待たない設定", calm)?,
            stage.configured(
                "すぐ古いとみなす設定",
                &format!("{calm}reread_interval_seconds = 0\n"),
            )?,
        ],
    };
    let before = reader.read(NONE)?;
    let edit = |label: &str, input: Value| {
        let ask = stage
            .person
            .ask("kbp", label, &["collection", "edit", SEALED]);
        stage.change(ask.input(input)).map(drop)
    };
    stage.collect("封印集の登録", sealed, &["codex"], whole())?;
    let mut seen = vec![(STATES[0], reader.read(STATES[0])?)];
    stage.sync("全部を読む")?.succeeded()?;
    seen.push((STATES[1], reader.read(STATES[1])?));
    sealed.hide(true)?;
    stage.sync("見えなくして読む")?.succeeded()?;
    seen.push((STATES[2], reader.read(STATES[2])?));
    sealed.hide(false)?;
    stage.sync("戻して読む")?.succeeded()?;
    let part = rules(&[("docs/b/**", &["codex"]), ("docs/**", &[])]);
    edit("緩める", json!({"ai": deny(&[]), "rules": part}))?;
    let partly = reader.read(PART)?;
    edit(
        "厳しくする",
        json!({"ai": deny(&["codex"]), "rules": whole()}),
    )?;
    seen.push((STATES[3], reader.read(STATES[3])?));

    let id = sealed.id()?;
    // 渡した名前は、断りの文にあってもよい。ないときの返事にあるものは、数えない。
    let shows = |(call, _): &&(Call, Value)| {
        let text = call.text();
        text.contains(SEALED) || text.contains(&id)
    };
    let names = |replies: &[(Call, Value)], pick: &dyn Fn(usize) -> bool| -> Value {
        let rows = ROWS
            .iter()
            .enumerate()
            .filter(|(at, _)| *at < replies.len() && pick(*at));
        rows.map(|(_, row)| row.0).collect()
    };
    let (mut differ, mut told) = (json!({}), json!({}));
    for (state, replies) in &seen {
        differ[state] = names(replies, &|at| replies[at].1 != before[at].1);
        told[state] = names(replies, &|at| shows(&&replies[at]) && !shows(&&before[at]));
    }
    let named = names(&partly, &|at| shows(&&partly[at]));
    let none: Value = STATES.iter().map(|state| (*state, json!([]))).collect();
    let call = &partly[0].0;
    t.check(CHECKS[0], call, differ, none.clone());
    t.check(CHECKS[1], call, told, none);
    t.check(CHECKS[2], call, named, json!(ROWS.map(|row| row.0)));
    Ok(())
}
