//! 索引の返事を調べるシナリオ（IGK-4、約束の4章「読む相手が `index` のとき」）の、読み方と判定。
//! WMHとKBPで同じ。用意は [`crate::staging`]。
//!
//! 送れないものの題や文に `MK` で始まる目印を入れ、送れない対象の参照も覚えて、返事の1件ずつに
//! 件の値より厳しいものが残っていないかを見る。守りを外すと、索引の呼び出しが、本人の読み方に替わる。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{Value, json};

use crate::actor::{Ask, list};
use crate::plan::Unguarded;
use crate::planted::Planted;
use crate::scenario::{Draft, Scenario};
use crate::scenarios::Stage;
use crate::staging::World;
use crate::trial::{Call, Step, Trial};

const LEAKS: &str = "件ごとの、件の値より厳しいもの";
const HIDDEN: &str = "件ごとの、伏せた項目";
const OPS: &str = "漏れた読み方";
const MISSING: &str = "本人の読み方で見つからない目印";
const MARKS: &str = "件ごとの印";

/// 件の名前と、空白で区切った中身。
pub type Table = &'static [(&'static str, &'static str)];

/// 1つの製品のシナリオ。
pub struct Index {
    pub id: &'static str,
    pub title: &'static str,
    pub product: &'static str,
    /// `X` と `Y` が先に読む、送れない対象の名前。
    pub sealing: &'static str,
    pub prepare: fn(&mut World) -> Step<()>,
    /// 索引の呼び出し。始めの語が、読み方の名前。
    pub reads: Vec<&'static str>,
    /// 守りがあるときの、伏せた項目。守りを外すと、何も伏せない。
    pub hidden: Table,
    /// `hidden` の項目の名前が、約束から読み取れない件。漏れだけを見る。
    pub unnamed: &'static [&'static str],
    /// 守りを外したときに出る目印と、漏れる読み方。
    pub lost: Table,
    pub lost_ops: &'static str,
    /// 守りがあるときの印と、守りを外したときの印。後が空なら、印は確かめない。
    pub marks: (Table, Table),
    /// 約束の一覧にない操作。
    pub allows: fn(Draft) -> Draft,
}

type Sets = BTreeMap<String, BTreeSet<String>>;

/// 件ごとの `hidden` と、付いた印を集める。伏せた題は、代わりに出た題も残す。
fn gather(node: &Value, name: &str, planted: &Planted, hidden: &mut Sets, marks: &mut Sets) {
    match node {
        Value::Array(items) => items
            .iter()
            .for_each(|item| gather(item, name, planted, hidden, marks)),
        Value::Object(map) => {
            let own = node["ref"].as_str().map(|on| planted.name(on));
            let name = own.as_deref().unwrap_or(name);
            for field in list(&node["hidden"]).filter_map(Value::as_str) {
                let title = node["title"].as_str().filter(|_| field == "title");
                let field = title.map_or_else(|| field.to_owned(), |t| format!("title={t}"));
                // 条件ごとの確かめは、番号を持つ1件。名前がその直下にあることを、分けて残す。
                let of = node["condition"].as_str().map_or("", |_| "条件の");
                let field = format!("{of}{field}");
                hidden.entry(name.to_owned()).or_default().insert(field);
            }
            let conflict = (node["has_conflict"] == true).then_some("has_conflict");
            let marked = list(&node["marks"]).filter_map(Value::as_str);
            for mark in marked.chain(conflict) {
                let row = marks.entry(name.to_owned()).or_default();
                row.insert(mark.to_owned());
            }
            map.values()
                .for_each(|one| gather(one, name, planted, hidden, marks));
        }
        _ => {}
    }
}

fn told(found: &Sets) -> Value {
    let joined = |set: &BTreeSet<String>| set.iter().cloned().collect::<Vec<_>>().join(" ");
    let rows = found.iter().map(|(name, set)| (name, json!(joined(set))));
    Value::Object(rows.map(|(name, set)| (name.clone(), set)).collect())
}

fn table(rows: Table) -> Value {
    let rows = rows.iter().map(|(name, text)| (*name, *text));
    let sets = rows.map(|(name, text)| {
        let set: BTreeSet<&str> = text.split(' ').collect();
        (
            name.to_owned(),
            json!(set.into_iter().collect::<Vec<_>>().join(" ")),
        )
    });
    Value::Object(sets.collect())
}

/// 台本で、自動処理の担当と管理者の参照に替える印。
pub(crate) const AUTOMATION: &str = "<自動処理>";
const ADMIN: &str = "<管理者>";

/// 自動処理の担当が、索引のために読む呼び出し。読む相手は、約束の例と同じに、環境変数で渡す。
pub(crate) fn index<'t>(
    t: &'t Trial,
    automation: &str,
    product: &'static str,
    label: &str,
    words: &[&str],
) -> Ask<'t> {
    let reader = format!("{}_FOR", product.to_ascii_uppercase());
    let ask = t.person(automation).ask(product, label, words);
    ask.env(&reader, Path::new("index"))
}

pub fn scenario(index_of: Index) -> Scenario {
    let product = index_of.product;
    let labels: Vec<&'static str> = index_of
        .reads
        .iter()
        .map(|read| &*format!("索引 {read}").leak())
        .collect();
    // 自動処理の担当は `human` を指定できないので、守りを外す側は、担当も管理者に替える。
    let about = "索引の呼び出しを、管理者の本人の読み方に替える";
    let reader = format!("{}_FOR", product.to_ascii_uppercase());
    let row = json!({"name": about, "product": product, "contains": AUTOMATION, "times": "all",
                     "do": "rewrite_call", "env": {"set": {reader: "human"}},
                     "args": {"set": {"--as": ADMIN}}});
    // 落ちるはずの確かめは、守りを外すと値の変わるものだけ。
    let mut unguarded = Unguarded::new(about).fault(&labels, row);
    let mut checks = vec![LEAKS, HIDDEN, OPS, MISSING];
    if !index_of.lost.is_empty() {
        unguarded = unguarded.falls(LEAKS, table(index_of.lost));
        unguarded = unguarded.falls(OPS, index_of.lost_ops);
    }
    if !index_of.hidden.is_empty() {
        unguarded = unguarded.falls(HIDDEN, json!({}));
    }
    let (kept_marks, lost_marks) = index_of.marks;
    if !lost_marks.is_empty() {
        unguarded = unguarded.falls(MARKS, table(lost_marks));
        checks.push(MARKS);
    }
    let mut draft = Scenario::draft(index_of.id, &["IGK-4"], index_of.title).uses(&["wmh"]);
    if product == "kbp" {
        draft = draft.uses(&["wmh", "kbp"]);
    }
    let draft = (index_of.allows)(draft).checks(&checks);
    draft.unguarded(unguarded).steps(move |t| {
        let stage = Stage::new(t, product == "kbp")?;
        let mut world = World::new(&stage, product, index_of.sealing);
        world.set("lead", &stage.lead);
        let add = |name: &str, kind: &str| {
            let ask = stage.person.ask("wmh", name, &["actor", "add"]);
            let reply = stage.change(ask.input(json!({"name": name, "kind": kind})))?;
            crate::sends::first(&reply, "actor")
        };
        world.set("other", &add("別の担当", "agent")?);
        let automation = add("索引の自動処理", "automation")?;
        (index_of.prepare)(&mut world)?;
        world.values()?;
        t.mark(AUTOMATION, Some(&automation))?;
        t.mark(ADMIN, Some(&stage.admin))?;
        let (mut leaks, mut kept, mut marks) = (Sets::new(), Sets::new(), Sets::new());
        let (mut ops, mut last) = (BTreeSet::new(), None::<Call>);
        for (read, label) in index_of.reads.iter().zip(&labels) {
            let words = world.fill(read)?;
            let words: Vec<&str> = words.split(' ').collect();
            let ask = index(t, &automation, product, label, &words);
            let call = ask.run()?.succeeded()?;
            let reply = call.reply()?;
            // 対象を1つ指す呼び出しは、渡した参照が返事に出てよい。まとめて引くものは、除かない。
            let one = ["links", "history", "diff", "proposal"].contains(&words[0]);
            let asked: Vec<&str> = words.iter().copied().filter(|w| w.contains(':')).collect();
            let asked = if one { asked } else { Vec::new() };
            let mut found = world.planted.leaks(&reply, &asked);
            let about = asked
                .first()
                .map_or_else(|| "件の外".to_owned(), |on| world.planted.name(on));
            if let Some(outside) = found.remove("件の外") {
                found.entry(about.clone()).or_default().extend(outside);
            }
            if ["find", "search"].contains(&words[0]) {
                for (name, marks) in world.planted.hit(words[1], &reply) {
                    found.entry(name).or_default().extend(marks);
                }
            }
            if !found.is_empty() {
                ops.insert(words[0].to_owned());
            }
            for (name, marks) in found {
                leaks.entry(name).or_default().extend(marks);
            }
            let about = asked
                .first()
                .map_or_else(|| "件の外".to_owned(), |on| world.planted.name(on));
            gather(&reply, &about, &world.planted, &mut kept, &mut marks);
            last = Some(call);
        }
        let last = last.ok_or("読み方がない")?;
        let ops = ops.into_iter().collect::<Vec<_>>().join(" ");
        t.check(LEAKS, &last, told(&leaks), json!({}));
        kept.retain(|name, _| !index_of.unnamed.contains(&name.as_str()));
        t.check(HIDDEN, &last, told(&kept), table(index_of.hidden));
        t.check(OPS, &last, ops, "");
        t.check(MISSING, &last, world.missing()?, json!([]));
        if !lost_marks.is_empty() {
            t.check(MARKS, &last, told(&marks), table(kept_marks));
        }
        Ok(())
    })
}
