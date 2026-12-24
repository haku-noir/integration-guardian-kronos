//! KBPの変更案と、採用の後に残ったもの。
//!
//! 採用の記録の件数は、直接には数えられない。変更案の状態と更新番号、知識とその版の数で見る。
//! `proposal show`（`decisions`）と `changes` を製品が扱えるようになったら、そこから数える形に直す。

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::actor::Person;
use crate::trial::{Call, Step};
use crate::wmh::bare;

/// 新しい知識を1つ作る変更案。
pub const DRAFT: &str = "---
action: new
kind: finding
title: 架空の知識
summary: 架空の要点
about: 架空の対象
reason: 架空の理由
support: hypothesis
impact: normal
env_note:
works: []
topics: [架空]
cues: []
basis: []
replaces: []
evidence: []
relations: []
show: []
hide: []
---
## 当てはまる場面
架空の場面
## 当てはまらない場面
架空のほかの場面
## 例外
- 架空の例外
## 確認範囲と欠落
架空の範囲
## 本文
架空の本文
";

/// [`DRAFT`] を採用した知識の、項目と値。
pub fn drafted() -> Vec<(&'static str, Value)> {
    vec![
        ("/state", json!("current")),
        ("/title", json!("架空の知識")),
        ("/summary", json!("架空の要点")),
        ("/detail/kind", json!("finding")),
        ("/detail/support", json!("hypothesis")),
        ("/detail/impact", json!("normal")),
        ("/detail/topics", json!(["架空"])),
        ("/detail/applies_when", json!("架空の場面")),
        ("/detail/not_when", json!("架空のほかの場面")),
        ("/detail/exceptions", json!(["架空の例外"])),
        ("/detail/checked_scope", json!("架空の範囲")),
        ("/detail/body", json!("架空の本文")),
    ]
}

/// 場所にある知識の全部と、変更案。
pub struct Adopted {
    /// 変更案を読んだ呼び出し。
    pub call: Call,
    /// 知識は、版ごとに `created`。変更案は、出したときから変わっていれば、今の状態。
    pub left: Vec<(String, String)>,
    pub things: BTreeMap<String, Value>,
    /// `resolve` と `show` で、あるかないかの答えが違う知識。
    pub split: Vec<String>,
}

impl Person<'_> {
    /// `rev` は、変更案を出したときの更新番号。変更案の `show` は、まだ扱えないので `resolve` で読む。
    pub fn adopted(&self, label: &str, proposal: &str, rev: &str) -> Step<Adopted> {
        let found = self.export(&format!("{label}（書き出し）"), "knowledge")?;
        let asked: Vec<&String> = found.iter().collect();
        let shown = self.opened(label, "show", &asked)?;
        let resolved = self.opened(label, "resolve", &asked)?;
        let label = format!("{label}（変更案）");
        let call = self.ask("kbp", &label, &["resolve", proposal]).run()?;
        let item = call.whole()?["data"]["items"][0].clone();
        if item["status"] != "ok" || item["ref"].as_str().map(bare) != Some(proposal) {
            return Err(format!("変更案を開けない: {item}"));
        }
        let mut left = changed(proposal, &item, rev);
        let mut things = BTreeMap::from([(proposal.to_owned(), item)]);
        let mut split = Vec::new();
        for ((entry, shown), resolved) in found.iter().zip(shown).zip(resolved) {
            if shown["status"] != resolved["status"] {
                split.push(entry.clone());
            }
            left.extend(versions(entry, &shown)?);
            if shown["status"] == "ok" {
                things.insert(entry.clone(), shown);
            }
        }
        Ok(Adopted {
            call,
            left,
            things,
            split,
        })
    }
}

/// 状態か更新番号が、出したときと違えば、今の状態。
fn changed(proposal: &str, item: &Value, rev: &str) -> Vec<(String, String)> {
    let state = item["state"].as_str().unwrap_or("読めない");
    let same = state == "open" && rev.parse().is_ok_and(|rev: u64| item["rev"] == rev);
    let now = (!same).then(|| (proposal.to_owned(), state.to_owned()));
    now.into_iter().collect()
}

/// 知識の版の数だけ、`created` を並べる。知識でないIDなら、空。
fn versions(entry: &str, shown: &Value) -> Step<Vec<(String, String)>> {
    let count = match (shown["status"].as_str(), shown["current_version"].as_u64()) {
        (Some("not_found"), _) => 0,
        (Some("ok"), Some(count @ 1..)) => count,
        _ => return Err(format!("知識か確かめられない: {shown}")),
    };
    let one = (entry.to_owned(), "created".to_owned());
    Ok((0..count).map(|_| one.clone()).collect())
}

/// 余分な版と、変更案の変化は、見えるまま残る。
#[test]
fn extra_versions_and_changed_proposals_are_seen() {
    let count = |item: Value| versions("k", &item).map(|rows| rows.len());
    assert_eq!(count(json!({"status": "ok", "current_version": 1})), Ok(1));
    assert_eq!(count(json!({"status": "ok", "current_version": 2})), Ok(2));
    assert_eq!(count(json!({"status": "not_found"})), Ok(0));
    assert!(count(json!({"status": "withheld"})).is_err());
    assert!(count(json!({"status": "ok"})).is_err());
    let told = |state: &str, rev: u64| changed("p", &json!({"state": state, "rev": rev}), "1");
    assert!(told("open", 1).is_empty());
    assert_eq!(told("open", 2), [("p".to_owned(), "open".to_owned())]);
    assert_eq!(told("accepted", 2)[0].1, "accepted");
}
