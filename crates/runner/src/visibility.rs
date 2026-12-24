//! 後から公開範囲を厳しくするシナリオ（S5、約束の4章）。
//!
//! 元から先へ伝わることだけを、外すことはできない。代わりに、送れなくする相手を替える。

use serde_json::{Value, json};

use crate::actor::list;
use crate::adoption::{DRAFT, loosened};
use crate::plan::{Allowed, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{answer, first, proposing};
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
    /// Cを、どちらの製品でも `visibility` で緩める。
    Direct(Who),
}
use Act::{Direct, Loosen, Tighten};
use Who::{Agent, Person, Proxy};

/// 呼び出しの名前、操作、守りありと、守りを外したときの結果。結果は、答え、変わったと返した対象、
/// AとBとCの送れないプロバイダ、`codex` の担当が開けた対象。
type Row = (&'static str, Act, &'static str, &'static str);

/// 守りを外すと、相手が替わる呼び出し。
const FROM_A: &str = "Aを送れなくする";
const CHECKS: [&str; 2] = ["操作ごとの結果", "開けない対象の、題か本文が出た"];

/// Bは、Aを元に書いたもの。Cは、Bを元に書いたもの。
#[rustfmt::skip]
const ROWS: [Row; 8] = [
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
    ("直に緩める（エージェント）", Direct(Agent),
     "needs_person |  | agy+codex agy+codex agy | C", "needs_person |  | agy+codex agy+codex codex | "),
];

/// 2製品で、約束が違う所。KBPの知識は、本人でも、変更案でしか緩められない。
#[rustfmt::skip]
fn last(product: &str) -> Row {
    let (kept, lost) = match product {
        "kbp" => ("blocked |  | agy+codex agy+codex agy | C", "blocked |  | agy+codex agy+codex codex | "),
        _ => ("ok | C | agy+codex agy+codex - | C", "ok | C | agy+codex agy+codex - | C"),
    };
    ("直に緩める（本人）", Direct(Person), kept, lost)
}

fn tightened(id: &'static str, product: &'static str) -> Scenario {
    let title = "元にしたものを順に送れなくし、伝わり方と、緩められる人を見る";
    let rows = move || ROWS.into_iter().chain([last(product)]);
    let row = json!({"name": "送れなくする相手を替える", "product": product, "op": "visibility",
                     "contains": format!("{FROM_A}.json"), "do": "rewrite_call",
                     "input": {"set": {"$.ai.except": {"agy": "deny"}}}});
    let lost: Value = rows()
        .map(|(name, _, _, lost)| (name, json!(lost)))
        .collect();
    let unguarded = Unguarded::new("codex ではなく、agy に送れなくする")
        .fault(&[FROM_A], row)
        .falls(CHECKS[0], lost);
    let mut draft = Scenario::draft(id, &["IGK-4", "IGK-5", "IGK-6"], title).uses(&["wmh"]);
    if product == "kbp" {
        let reason = "KBPだけが持つ操作（source add）で、約束の一覧にない";
        let source = Allowed {
            reason,
            ..proposing("Aを作る")
        };
        draft = draft.uses(&["wmh", "kbp"]).allow(source);
        let loosens = rows().filter(|row| matches!(row.1, Loosen(_)));
        let loosens = loosens.map(|row| &*format!("{}（案）", row.0).leak());
        for at in ["Bを作る", "Cを作る"].into_iter().chain(loosens) {
            draft = draft.allow(proposing(at));
        }
    }
    draft.checks(&CHECKS).unguarded(unguarded).steps(move |t| {
        let stage = Stage::new(t, product == "kbp")?;
        let a = make(&stage, product, "Aを作る", None)?;
        let b = make(&stage, product, "Bを作る", Some(&a))?;
        let c = make(&stage, product, "Cを作る", Some(&b))?;
        let chain = [&*a, &*b, &*c];
        let refs = chain.map(|on| format!("{on}@1"));
        let codex = t.agent("codex", &stage.lead)?;
        let (mut table, mut leaks, mut last) = (json!({}), Vec::new(), None);
        for (name, act, ..) in rows() {
            let call = perform(&stage, product, chain, name, act)?;
            let reply = call.reply()?;
            let [a, b, c] = refs.each_ref().map(String::as_str);
            let words = ["show", a, b, c];
            let ask = stage.person.ask(product, &format!("{name}の後"), &words);
            let values = ask.run()?.whole()?["data"]["items"].clone();
            let ask = codex.ask(product, &format!("{name}の後に開く"), &words);
            let shown = ask.run()?.reply()?["data"]["items"].clone();
            let (mut changed, mut denied, mut open) = (String::new(), Vec::new(), String::new());
            for (at, letter) in refs.iter().zip(["A", "B", "C"]) {
                let find = |items: &Value| list(items).find(|item| item["ref"] == **at).cloned();
                let no = || format!("{letter}の答えがない");
                changed += find(&reply["data"]["items"]).map_or("", |_| letter);
                denied.push(denies(&find(&values).ok_or_else(no)?["ai"]));
                let shown = find(&shown).ok_or_else(no)?;
                if shown["status"] == "ok" {
                    open += letter;
                } else if shown.to_string().contains("架空") {
                    leaks.push(format!("{name}: {letter}"));
                }
            }
            let told = answer(&reply);
            let (told, denied) = (told.as_str().unwrap_or("読めない"), denied.join(" "));
            table[name] = json!(format!("{told} | {changed} | {denied} | {open}"));
            last = Some(call);
        }
        let call = last.ok_or("操作がない")?;
        let kept: Value = rows()
            .map(|(name, _, kept, _)| (name, json!(kept)))
            .collect();
        t.check(CHECKS[0], &call, table, kept);
        t.check(CHECKS[1], &call, leaks, json!([]));
        Ok(())
    })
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

/// `of` を元にしたものを、エージェントが作る。KBPでは資料と知識、WMHでは文書。参照に版はない。
fn make(stage: &Stage, product: &'static str, label: &str, of: Option<&str>) -> Step<String> {
    let of = of.map(|of| format!("{of}@1"));
    let (kind, words, input) = match (product, &of) {
        ("kbp", Some(of)) => {
            let text = DRAFT.replace("basis: []", &format!("basis: [{of}]"));
            // 同じ題の知識を、二つ作らない。
            let text = text.replace("架空の知識", &format!("架空の知識 {label}"));
            let made = stage.proposal(label, &text)?;
            return stage.accepted(&format!("{label}（採用）"), &made);
        }
        ("kbp", None) => {
            let input = json!({"class": "paper", "title": "架空の資料", "summary": "架空の要点",
                               "place": "架空の棚"});
            ("source", ["source", "add"], input)
        }
        _ => {
            let input = json!({"title": "架空の文書", "summary": "架空の要点", "body": "架空の本文",
                               "state": "current", "derived_from": Vec::from_iter(of)});
            ("doc", ["doc", "add"], input)
        }
    };
    let ask = stage.agent.ask(product, label, &words);
    first(&stage.change(ask.input(input))?, kind)
}

fn perform(
    stage: &Stage,
    product: &'static str,
    chain: [&str; 3],
    name: &str,
    act: Act,
) -> Step<Call> {
    let (at, all, who) = match act {
        Tighten(at, all) => (at, all, Agent),
        Loosen(who) | Direct(who) => (2, &[][..], who),
    };
    let except: Value = all.iter().map(|one| (*one, json!("deny"))).collect();
    let mut input = json!({"ai": {"all": "allow", "except": except}, "reason": "架空の訳"});
    let mut words = ["visibility", chain[at]].map(str::to_owned).to_vec();
    if product == "kbp" && matches!(act, Loosen(_)) {
        let text = loosened(&format!("{}@1", chain[at]));
        let (on, rev) = stage.proposal(&format!("{name}（案）"), &text)?;
        let accept = ["proposal", "accept", &format!("{on}@1"), "--expect", &rev];
        (words, input) = (accept.map(str::to_owned).to_vec(), json!({}));
    }
    if who == Proxy {
        let source = format!("acz:thread/{}#turn=7", stage.t.id());
        words.extend(["--decided-by", &stage.admin, "--source", &source].map(str::to_owned));
    }
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let ask = match who {
        Person => stage.person.ask(product, name, &words),
        _ => stage.agent.ask(product, name, &words),
    };
    ask.op(&stage.t.id()).input(input).run()
}
