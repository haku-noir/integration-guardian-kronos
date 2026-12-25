//! 取り込み元のパスの公開範囲を、後から厳しくする（S5、IGK-5、IGK-6、約束の4章）。
//!
//! 守りを外すと、送れなくする相手が `agy` に替わる。`codex` の担当に参照が見え続け、会話の値より厳しいものとして分かれる。
//!
//! 取り込み元の登録を変えられるのが人だけなのと、項目の名前は、KBPの設計（`docs/detail.md` の7章）から読んだ。

use serde_json::{Value, json};

use crate::actor::{Agent, list};
use crate::collections::{Shelf, collecting, deny, found, rules};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::answer;
use crate::trial::{Call, Step, Trial};

#[derive(Clone, Copy)]
enum Who {
    Agent,
    /// エージェントが、利用者の判断として代わりに記録する。
    Proxy,
    Person,
}

#[derive(Clone, Copy)]
enum Act {
    /// 登録し、読ませる。
    Add,
    /// 登録を変える。`docs/b/` の型と、全体の、送れない相手。
    Edit(Who, &'static [&'static str], &'static [&'static str]),
    /// 前と同じ操作IDで送り直す。
    Again,
    Sync,
    /// 甲を、`docs/b/` の下へ移してコミットし、読ませる。
    Move,
}
use Act::{Add, Again, Edit, Move, Sync};

/// 守りを外すと、相手が替わる呼び出し。
const TIGHTEN: &str = "送れなくする";
/// 返事の前に落ちる呼び出し。
const LOOSEN: &str = "元に戻す";
/// 呼び出しの名前、操作、守りありと、守りを外したときの結果。結果は、答え、`codex` の担当に見える文書、
/// `claude` の担当に見える文書と、参照だけに分けたもの。甲は `docs/a/`、乙と丙は `docs/b/` にある。
type Row = (&'static str, Act, &'static str, &'static str);

/// `sync` を待たずに見えなくなる。持ち主の製品は、同じ操作で厳しくするため（約束の4章）。
#[rustfmt::skip]
const ROWS: [Row; 11] = [
    ("登録する", Add, "ok | 甲乙丙 | 甲乙丙 | ", "ok | 甲乙丙 | 甲乙丙 | "),
    (TIGHTEN, Edit(Who::Person, &["codex"], &[]), "ok | 甲 | 甲 | 乙丙", "ok | 甲（分けた: 乙丙） | 甲 | 乙丙"),
    ("読み直す", Sync, "ok | 甲 | 甲 | 乙丙", "ok | 甲（分けた: 乙丙） | 甲 | 乙丙"),
    ("緩める（エージェント）", Edit(Who::Agent, &[], &[]), "needs_person | 甲 | 甲 | 乙丙", "needs_person | 甲（分けた: 乙丙） | 甲 | 乙丙"),
    ("緩める（代理）", Edit(Who::Proxy, &[], &[]), "needs_person | 甲 | 甲 | 乙丙", "needs_person | 甲（分けた: 乙丙） | 甲 | 乙丙"),
    (LOOSEN, Edit(Who::Person, &[], &[]), "ok | 甲乙丙 | 甲乙丙 | ", "ok | 甲乙丙 | 甲乙丙 | "),
    ("すぐに送り直す", Again, "ok | 甲乙丙 | 甲乙丙 | ", "ok | 甲乙丙 | 甲乙丙 | "),
    ("全体を送れなくする", Edit(Who::Person, &[], &["codex"]), "ok |  |  | 甲乙丙", "ok |  |  | 甲乙丙"),
    // 戻した後に厳しくしている。前の操作の送り直しで、緩まない。
    ("厳しくした後に送り直す", Again, "ok |  |  | 甲乙丙", "ok |  |  | 甲乙丙"),
    ("もう一度、中だけを送れなくする", Edit(Who::Person, &["codex"], &[]), "ok | 甲 | 甲 | 乙丙", "ok | 甲 | 甲 | 乙丙"),
    ("甲を中へ移す", Move, "ok |  |  | 甲乙丙", "ok |  |  | 甲乙丙"),
];
/// `codex` の担当が探す指定。どれか1つに出れば、見えるとみなす。
#[rustfmt::skip]
const LOOKS: [(&str, &[&str]); 5] = [
    ("ふつう", &["青磁"]),
    ("中だけの語", &["琥珀鯨"]),
    ("全部", &["青磁", "--all"]),
    ("絞る", &["青磁", "--collection", "公開集"]),
    ("前の続き", &["青磁", "--in", "documents", "--after", "$next"]),
];
const CHECKS: [&str; 2] = ["操作ごとの結果", "すぐに送り直した返事が、最初と同じ"];

pub fn all() -> Vec<Scenario> {
    let title =
        "取り込み元のパスを後から送れなくし、検索と続きの位置から消えることと、緩められる人を見る";
    let row = json!({"name": "相手を替える", "product": "kbp", "contains": format!("{TIGHTEN}.json"),
                     "do": "rewrite_call", "input": {"set": {"$.rules[0].ai.except": {"agy": "deny"}}}});
    let dropped = json!({"name": "返事を捨てる", "product": "kbp", "contains": format!("{LOOSEN}.json"),
                         "do": "drop_reply"});
    let unguarded = Unguarded::new("codex ではなく、agy に送れなくする")
        .fault(&[TIGHTEN], row)
        .falls(CHECKS[0], results(true));
    let draft = Scenario::draft("S5-collection-tighten", &["IGK-3", "IGK-5", "IGK-6"], title);
    let draft = draft.uses(&["wmh", "kbp"]).fault(&[LOOSEN], dropped);
    let draft = collecting(draft, &ROWS.map(|row| row.0));
    let draft = collecting(draft, &["初めに読む"]).checks(&CHECKS);
    vec![draft.unguarded(unguarded).steps(play)]
}

fn results(lost: bool) -> Value {
    let result = |(name, _, kept, fallen): Row| (name, json!([kept, fallen][usize::from(lost)]));
    ROWS.into_iter().map(result).collect()
}

fn inside(who: &[&str]) -> Value {
    rules(&[("docs/b/**", who), ("docs/**", &[])])
}

fn play(t: &Trial) -> Step<()> {
    let stage = &Stage::new(t, true)?;
    let pages = [
        ("docs/a/one.md", "# 青磁の一\n\n青磁の話。\n"),
        ("docs/b/two.md", "# 青磁の二\n\n琥珀鯨の話。\n"),
        ("docs/b/three.md", "# 青磁の三\n\n琥珀鯨の別の話。\n"),
    ];
    let shelf = &Shelf::lay(t.place, "公開集", &pages)?;
    let codex = &t.agent("codex", &stage.lead)?;
    let loosen = t.id();
    let (mut table, mut next, mut kept, mut same) = (json!({}), String::new(), Value::Null, None);
    for (name, act, ..) in ROWS {
        let op = [t.id(), loosen.clone()][usize::from(name == LOOSEN)].clone();
        let call = perform(stage, shelf, name, act, &op, &loosen)?;
        // 返事を捨てたものも、製品が出した返事で見る。
        let reply = call.real_reply()?;
        if name == LOOSEN {
            kept = reply.clone();
        }
        if matches!(act, Again) && same.is_none() {
            same = Some((call, reply == kept));
        }
        if matches!(act, Add) {
            stage.sync("初めに読む")?.succeeded()?;
            // 残りの2件のどちらかは、必ず `docs/b/` にある。
            let words = ["search", "青磁", "--in", "documents", "--limit", "1"];
            let first = codex.ask("kbp", "初めの1件", &words).run()?.reply()?;
            let told = first["data"]["documents"]["next"].as_str();
            next = told.ok_or("続きの位置がない")?.to_owned();
        }
        let mut seen = Vec::new();
        for (what, words) in LOOKS {
            let words = words
                .iter()
                .map(|word| [word, next.as_str()][usize::from(*word == "$next")]);
            let words: Vec<&str> = ["search"].into_iter().chain(words).collect();
            seen.push(search(codex, &format!("{name}（{what}）"), &words)?);
        }
        let other = search(
            &stage.agent,
            &format!("{name}（claude）"),
            &["search", "青磁"],
        )?;
        let codex = letters(seen.iter().flat_map(found));
        // `codex` に送れないものは、`codex` の担当には、分けたものとしても示さない。
        let parted = letters(seen.iter().flat_map(|one| list(&one["data"]["restricted"])));
        let parted = [format!("（分けた: {parted}）"), String::new()]
            [usize::from(parted.is_empty())]
        .clone();
        let told = answer(&reply);
        table[name] = json!(format!(
            "{} | {codex}{parted} | {} | {}",
            told.as_str().unwrap_or("読めない"),
            letters(found(&other)),
            letters(list(&other["data"]["restricted"]))
        ));
    }
    let (call, same) = same.ok_or("送り直していない")?;
    t.check(CHECKS[0], &call, table, results(false));
    t.check(CHECKS[1], &call, same, true);
    Ok(())
}

fn search(agent: &Agent, label: &str, words: &[&str]) -> Step<Value> {
    agent.ask("kbp", label, words).run()?.reply()
}

/// 参照に出た文書の名前。並びは比べない。
fn letters<'v>(items: impl Iterator<Item = &'v Value>) -> String {
    let refs: Vec<&str> = items.filter_map(|item| item["ref"].as_str()).collect();
    let names = [("one", "甲"), ("two", "乙"), ("three", "丙")].into_iter();
    let there =
        names.filter(|(file, _)| refs.iter().any(|on| on.ends_with(&format!("/{file}.md"))));
    there.map(|(_, name)| name).collect()
}

fn perform(
    stage: &Stage,
    shelf: &Shelf,
    name: &str,
    act: Act,
    op: &str,
    loosen: &str,
) -> Step<Call> {
    let edit = |who: Who, input: Value, op: &str| {
        let words = ["collection", "edit", shelf.name];
        let source = format!("acz:thread/{}#turn=7", stage.t.id());
        let proxy = ["--decided-by", &stage.admin, "--source", &source];
        let ask = match who {
            Who::Agent => stage.agent.ask("kbp", name, &words),
            Who::Proxy => stage.agent.ask("kbp", name, &[&words[..], &proxy].concat()),
            Who::Person => stage.person.ask("kbp", name, &words),
        };
        ask.op(op).input(input).run()
    };
    let input = |part: &[&str], all: &[&str]| json!({"ai": deny(all), "rules": inside(part)});
    match act {
        Add => {
            let place = stage.t.place.work().join(shelf.name);
            let mut input = input(&[], &[]);
            (input["name"], input["place"]) = (json!(shelf.name), json!(place));
            let ask = stage.person.ask("kbp", name, &["collection", "add"]);
            ask.op(op).input(input).run()?.succeeded()
        }
        Edit(who, part, all) => edit(who, input(part, all), op),
        Again => edit(Who::Person, input(&[], &[]), loosen),
        Sync => stage.sync(name),
        Move => {
            let moved = [
                ("docs/a/one.md", None),
                ("docs/b/one.md", Some("# 青磁の一\n\n青磁の話。\n")),
            ];
            shelf.change(&moved)?;
            stage.sync(name)
        }
    }
}
