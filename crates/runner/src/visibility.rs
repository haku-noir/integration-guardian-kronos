//! 後から公開範囲を厳しくするシナリオ（S5、約束の4章）。
//!
//! 元から先へ伝わることだけを、外すことはできない。代わりに、送れなくする相手を替える。

use serde_json::{Value, json};

use crate::actor::{self, list};
use crate::adoption::{DRAFT, loosened};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{answer, first, proposing, sourcing};
use crate::trial::{Call, Step};

pub fn all() -> Vec<Scenario> {
    let ids = [("S5-kbp-tighten", "kbp"), ("S5-wmh-tighten", "wmh")];
    ids.map(|(id, product)| tightened(id, product)).into()
}

#[derive(Clone, Copy, PartialEq)]
enum Who {
    Agent,
    /// エージェントが、利用者の判断として代わりに記録する。
    Proxy,
    Person,
}

#[derive(Clone, Copy)]
enum Act {
    /// エージェントが、何番目かの対象を、このプロバイダに送れなくする。
    Tighten(usize, &'static [&'static str]),
    /// Cを、製品の決まった操作で緩める。KBPでは緩める変更案の採用、WMHでは `visibility`。
    Loosen(Who),
    /// 何番目かの対象を、どちらの製品でも `visibility` で緩める。
    Direct(usize, Who),
    /// `codex` の担当が、Aを、自分とこのプロバイダに送れなくする。
    Own(&'static [&'static str]),
}
use Act::{Direct, Loosen, Own, Tighten};
use Who::{Agent, Person, Proxy};

/// 呼び出しの名前、操作、守りありと、守りを外したときの結果。結果は、答え、変わったと返した対象、
/// 値を見る対象の送れないプロバイダ、`codex` の担当が開けた対象。
type Row = (&'static str, Act, &'static str, &'static str);

/// 守りを外すと、相手が替わる呼び出し。
const FROM_A: &str = "Aを送れなくする";
const ALL_VERSIONS: &str = "資料を、版を省いて送れなくする";
const ALL_DRAFTS: &str = "変更案を、版を省いて送れなくする";
const CHECKS: [&str; 2] = ["操作ごとの結果", "送れない対象の、題か参照が出た"];

/// Bは、Aを元に書いたもの。Cは、Bを元に書いたもの。
#[rustfmt::skip]
const ROWS: [Row; 10] = [
    ("Bを送れなくする", Tighten(1, &["codex"]),
     "ok | BC | - codex codex | A", "ok | BC | - codex codex | A"),
    ("Cを緩める", Loosen(Person),
     "ok | C | - codex - | AC", "ok | C | - codex - | AC"),
    // Bは先に厳しくなっている。それでも、その先のCまで伝わる。
    (FROM_A, Tighten(0, &["codex"]),
     "ok | AC | codex codex codex | ", "ok | ABC | agy agy+codex agy | AC"),
    ("緩める（エージェント）", Loosen(Agent),
     "needs_person |  | codex codex codex | ", "needs_person |  | agy agy+codex agy | AC"),
    ("緩める（代理）", Loosen(Proxy),
     "needs_person |  | codex codex codex | ", "needs_person |  | agy agy+codex agy | AC"),
    ("もう一度Cを緩める", Loosen(Person),
     "ok | C | codex codex - | C", "ok | C | agy agy+codex - | AC"),
    // 人が緩めた `codex` は、そのまま残る。
    ("Aをagyにも送れなくする", Tighten(0, &["agy", "codex"]),
     "ok | ABC | agy+codex agy+codex agy | C", "ok | AC | agy+codex agy+codex codex | "),
    ("直に緩める（エージェント）", Direct(2, Agent),
     "needs_person |  | agy+codex agy+codex agy | C", "needs_person |  | agy+codex agy+codex codex | "),
    ("Aを緩める", Direct(0, Person),
     "ok | A | - agy+codex agy | AC", "ok | A | - agy+codex codex | A"),
    // 新しく送れなくなったものは、返してよい。前から送れなかったBは、返さない。
    ("codex の担当が、Aを自分に送れなくする", Own(&["codex", "other"]),
     "ok | AC | codex+other agy+codex+other agy+codex+other | ",
     "ok | A | codex+other agy+codex+other codex+other | "),
];

const KBP_CHECK: &str = "版が2つあるものの、操作ごとの結果";

/// 指すのは、版を省いた資料、その版1、版2、版を省いた変更案。値を見るのは、資料の版1（前）と版2（今）、
/// 版1を元にした知識（K）、版2を元にした知識（L）、変更案の版1（案）と版2（直）。
#[rustfmt::skip]
const VERSIONS: [Row; 6] = [
    (ALL_VERSIONS, Tighten(0, &["codex"]),
     "ok | 今KL | codex codex codex codex - - | 案直", "ok | 今KL | agy agy agy agy - - | 前今KL案直"),
    ("資料を、版を省いて緩める", Direct(0, Person),
     "ok | 今 | codex - codex codex - - | 今案直", "ok | 今 | agy - agy agy - - | 前今KL案直"),
    ("前の版だけを緩める", Direct(1, Person),
     "ok | 前 | - - codex codex - - | 前今案直", "ok | 前 | - - agy agy - - | 前今KL案直"),
    ("今の版だけを送れなくする", Tighten(2, &["codex"]),
     "ok | 今 | - codex codex codex - - | 前案直", "ok | 今L | - codex agy agy+codex - - | 前K案直"),
    // 今の版の値は変わらない。それでも、前の版まで送れなくなる。
    ("今の版は送れないまま、版を省いて送れなくする", Tighten(0, &["codex"]),
     "ok | 今 | codex codex codex codex - - | 案直", "ok | 今K | codex codex agy+codex agy+codex - - | 案直"),
    (ALL_DRAFTS, Tighten(3, &["codex"]),
     "ok | 直 | codex codex codex codex codex codex | ",
     "ok | 直 | codex codex agy+codex agy+codex agy agy | 案直"),
];

/// 2製品で、約束が違う所。KBPの知識は、本人でも、変更案でしか緩められない。
#[rustfmt::skip]
fn last(product: &str) -> Row {
    let (kept, lost) = match product {
        "kbp" => ("blocked |  | codex+other agy+codex+other agy+codex+other | ",
                  "blocked |  | codex+other agy+codex+other codex+other | "),
        _ => ("ok | C | codex+other agy+codex+other - | C", "ok | C | codex+other agy+codex+other - | C"),
    };
    ("直に緩める（本人）", Direct(2, Person), kept, lost)
}

fn tightened(id: &'static str, product: &'static str) -> Scenario {
    let title = "元にしたものを順に送れなくし、伝わり方と、緩められる人を見る";
    let rows = move || ROWS.into_iter().chain([last(product)]);
    let row = |at: &str| {
        json!({"name": format!("{at}（相手を替える）"), "product": product, "op": "visibility",
               "contains": format!("{at}.json"), "do": "rewrite_call",
               "input": {"set": {"$.ai.except": {"agy": "deny"}}}})
    };
    let mut unguarded = Unguarded::new("codex ではなく、agy に送れなくする")
        .fault(&[FROM_A], row(FROM_A))
        .falls(CHECKS[0], results(rows(), true));
    let mut draft = Scenario::draft(id, &["IGK-4", "IGK-5", "IGK-6"], title)
        .uses(&["wmh"])
        .checks(&CHECKS);
    if product == "kbp" {
        for at in [ALL_VERSIONS, ALL_DRAFTS] {
            unguarded = unguarded.fault(&[at], row(at));
        }
        unguarded = unguarded.falls(KBP_CHECK, results(VERSIONS, true));
        draft = draft
            .uses(&["wmh", "kbp"])
            .checks(&[CHECKS[0], CHECKS[1], KBP_CHECK])
            .allow(sourcing("Aを作る"))
            .allow(sourcing("資料を作る"))
            .allow(sourcing("資料の版2"));
        let loosens = rows().filter(|row| matches!(row.1, Loosen(_)));
        let loosens = loosens.map(|row| &*format!("{}（案）", row.0).leak());
        let made = "Bを作る Cを作る Kを作る Lを作る 変更案を作る 変更案の版2";
        for at in made.split(' ').chain(loosens) {
            draft = draft.allow(proposing(at));
        }
    }
    draft.unguarded(unguarded).steps(move |t| {
        let stage = Stage::new(t, product == "kbp")?;
        let first = |on: &str| format!("{on}@1");
        let a = make(&stage, product, "Aを作る", None)?;
        let b = make(&stage, product, "Bを作る", Some(&first(&a)))?;
        let c = make(&stage, product, "Cを作る", Some(&first(&b)))?;
        let seen = [&a, &b, &c].map(|on| first(on));
        let two = (product == "kbp").then(|| versions(&stage)).transpose()?;
        let seen = ("ABC", &seen[..]);
        let codex = t.agent("codex", &stage.lead)?;
        let (call, table, mut leaks) = play(&stage, &codex, product, &[a, b, c], seen, rows())?;
        t.check(CHECKS[0], &call, table, results(rows(), false));
        if let Some((on, seen)) = two {
            let seen = ("前今KL案直", &seen[..]);
            let (call, table, more) = play(&stage, &codex, product, &on, seen, VERSIONS)?;
            t.check(KBP_CHECK, &call, table, results(VERSIONS, false));
            leaks.extend(more);
        }
        t.check(CHECKS[1], &call, leaks, json!([]));
        Ok(())
    })
}

/// 表の、操作ごとの結果。`lost` は、守りを外したとき。
fn results(rows: impl IntoIterator<Item = Row>, lost: bool) -> Value {
    let result = |(name, _, kept, fallen)| (name, json!([kept, fallen][usize::from(lost)]));
    rows.into_iter().map(result).collect()
}

/// 版が2つある資料と変更案、資料の版ごとの知識。返すのは、[`VERSIONS`] の、指すものと、値を見るもの。
fn versions(stage: &Stage) -> Step<([String; 4], [String; 6])> {
    let source = make(stage, "kbp", "資料を作る", None)?;
    let [one, two] = [1, 2].map(|version| format!("{source}@{version}"));
    let words = ["source", "version", &one];
    let renew = stage.agent.ask("kbp", "資料の版2", &words);
    stage.change(renew.input(material("架空の資料の二")))?;
    let k = make(stage, "kbp", "Kを作る", Some(&one))? + "@1";
    let l = make(stage, "kbp", "Lを作る", Some(&two))? + "@1";
    let text = DRAFT.replace("架空の知識", "架空の知識の案");
    let (draft, _) = stage.proposal("変更案を作る", &text)?;
    let [old, new] = [1, 2].map(|version| format!("{draft}@{version}"));
    let text = text.replace("架空の要点", "直した要点");
    stage.written("変更案の版2", &["revise", &old], &text)?;
    let seen = [one.clone(), two.clone(), k, l, old, new];
    Ok(([source, one, two, draft], seen))
}

/// 表の操作を順に行う。`on` は操作で指すもの、`seen` は値を見るものの、表での文字と参照。返すのは、
/// 終わりの操作、操作ごとの結果、送れない対象の出た所。
fn play(
    stage: &Stage,
    codex: &actor::Agent,
    product: &'static str,
    on: &[String],
    (letters, seen): (&str, &[String]),
    rows: impl IntoIterator<Item = Row>,
) -> Step<(Call, Value, Vec<String>)> {
    let (mut table, mut leaks, mut last) = (json!({}), Vec::new(), None);
    for (name, act, ..) in rows {
        let call = perform(stage, codex, product, on, name, act)?;
        let reply = call.reply()?;
        if let Own(_) = act {
            let id = on[1].rsplit('/').next().unwrap_or_default();
            let told = call.text();
            for word in [id, "架空"].into_iter().filter(|word| told.contains(word)) {
                leaks.push(format!("{name}: {word}"));
            }
        }
        // 前から送れなかったBも変わったので、件数だけは返す。
        let count = reply["more"]["withheld"].as_u64();
        if matches!(act, Own(_)) && count.unwrap_or(0) == 0 {
            leaks.push(format!("{name}: 件数がない"));
        }
        let refs = seen.iter().map(String::as_str);
        let words: Vec<&str> = ["show"].into_iter().chain(refs).collect();
        let ask = stage.person.ask(product, &format!("{name}の後"), &words);
        let values = ask.run()?.whole()?["data"]["items"].clone();
        let ask = codex.ask(product, &format!("{name}の後に開く"), &words);
        let shown = ask.run()?.reply()?["data"]["items"].clone();
        let (mut changed, mut denied, mut open) = (String::new(), Vec::new(), String::new());
        for (at, letter) in seen.iter().zip(letters.chars()) {
            let find = |items: &Value| list(items).find(|item| item["ref"] == **at).cloned();
            let no = || format!("{letter}の答えがない");
            changed.extend(find(&reply["data"]["items"]).map(|_| letter));
            denied.push(denies(&find(&values).ok_or_else(no)?["ai"]));
            let shown = find(&shown).ok_or_else(no)?;
            if shown["status"] == "ok" {
                open.push(letter);
            } else if shown.to_string().contains("架空") {
                leaks.push(format!("{name}: {letter}"));
            }
        }
        let told = answer(&reply);
        let (told, denied) = (told.as_str().unwrap_or("読めない"), denied.join(" "));
        table[name] = json!(format!("{told} | {changed} | {denied} | {open}"));
        last = Some(call);
    }
    Ok((last.ok_or("操作がない")?, table, leaks))
}

/// 送れないプロバイダ。ほかの書き方なら、そのまま返す。
pub(crate) fn denies(ai: &Value) -> String {
    match ai["except"].as_object() {
        Some(except) if ai["all"] == "allow" && except.is_empty() => "-".into(),
        Some(except) if ai["all"] == "allow" && except.values().all(|word| word == "deny") => {
            except.keys().cloned().collect::<Vec<_>>().join("+")
        }
        _ => ai.to_string(),
    }
}

/// `of`（版まで書いた参照）を元にしたものを、エージェントが作る。KBPでは資料と知識、WMHでは文書。参照に版はない。
fn make(stage: &Stage, product: &'static str, label: &str, of: Option<&str>) -> Step<String> {
    let (kind, words, input) = match (product, of) {
        ("kbp", Some(of)) => {
            let text = DRAFT.replace("basis: []", &format!("basis: [{of}]"));
            // 同じ題の知識を、二つ作らない。
            let text = text.replace("架空の知識", &format!("架空の知識 {label}"));
            let made = stage.proposal(label, &text)?;
            return stage.accepted(&format!("{label}（採用）"), &made);
        }
        ("kbp", None) => ("source", ["source", "add"], material("架空の資料")),
        _ => {
            let input = json!({"title": "架空の文書", "summary": "架空の要点", "body": "架空の本文",
                               "state": "current", "derived_from": Vec::from_iter(of)});
            ("doc", ["doc", "add"], input)
        }
    };
    let ask = stage.agent.ask(product, label, &words);
    first(&stage.change(ask.input(input))?, kind)
}

/// 台帳に載せる資料。
fn material(title: &str) -> Value {
    json!({"class": "paper", "title": title, "summary": "架空の要点", "place": "架空の棚"})
}

fn perform(
    stage: &Stage,
    codex: &actor::Agent,
    product: &'static str,
    on: &[String],
    name: &str,
    act: Act,
) -> Step<Call> {
    let (at, all, who) = match act {
        Tighten(at, all) => (at, all, Agent),
        Own(all) => (0, all, Agent),
        Loosen(who) => (2, &[][..], who),
        Direct(at, who) => (at, &[][..], who),
    };
    let except: Value = all.iter().map(|one| (*one, json!("deny"))).collect();
    let mut input = json!({"ai": {"all": "allow", "except": except}, "reason": "架空の訳"});
    let mut words = ["visibility", &on[at]].map(str::to_owned).to_vec();
    if product == "kbp" && matches!(act, Loosen(_)) {
        let text = loosened(&format!("{}@1", on[at]));
        let (made, rev) = stage.proposal(&format!("{name}（案）"), &text)?;
        let accept = ["proposal", "accept", &format!("{made}@1"), "--expect", &rev];
        (words, input) = (accept.map(str::to_owned).to_vec(), json!({}));
    }
    if who == Proxy {
        let source = format!("acz:thread/{}#turn=7", stage.t.id());
        words.extend(["--decided-by", &stage.admin, "--source", &source].map(str::to_owned));
    }
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let ask = match who {
        Person => stage.person.ask(product, name, &words),
        _ if matches!(act, Own(_)) => codex.ask(product, name, &words),
        _ => stage.agent.ask(product, name, &words),
    };
    ask.op(&stage.t.id()).input(input).run()
}
