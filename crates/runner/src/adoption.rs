//! KBPの変更案と、採用の後に残ったもの。採用は、`proposal show` の判断の記録で数える。

use std::collections::BTreeMap;
use std::fs;

use serde_json::{Value, json};

use crate::actor::{Person, refs};
use crate::scenarios::Stage;
use crate::sends::first;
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

/// [`DRAFT`] を採用した知識（版まで書いた参照）の、中身を全部替える変更案。
pub fn revised(knowledge: &str) -> String {
    let action = format!("action: revise\ntarget: {knowledge}");
    let text = DRAFT.replace("action: new", &action);
    text.replace("架空の", "直した")
}

/// `knowledge`（版まで書いた参照）を、すべてのAIに送れるように緩める変更案。
pub fn loosened(knowledge: &str) -> String {
    format!(
        "---\naction: scope\ntarget: {knowledge}\nabout: 緩める要点\nreason: 架空の訳\nai: allow\nexternal:\n---\n"
    )
}

/// `knowledge`（版まで書いた参照）を、後のものを示さずに廃止する変更案。
pub fn retired(knowledge: &str) -> String {
    format!(
        "---\naction: retire\ntarget: {knowledge}\nabout: 廃止の要点\nreason: 架空の訳\nreplaced_by:\n---\n"
    )
}

impl Stage<'_> {
    /// エージェントが変更案を出す。返すのは、版のない参照と、更新番号。
    pub(crate) fn proposal(&self, label: &str, text: &str) -> Step<(String, String)> {
        self.written(label, &["add"], text)
    }

    /// 変更案の文を、`words`（`add` か `revise <参照>`）で渡す。返すものは、[`Stage::proposal`] と同じ。
    pub(crate) fn written(
        &self,
        label: &str,
        words: &[&str],
        text: &str,
    ) -> Step<(String, String)> {
        let file = self.t.place.dir.join(format!("turn/{label}.md"));
        fs::write(&file, text).map_err(|e| format!("変更案を書けない: {e}"))?;
        let file = file.to_string_lossy();
        let words = [&["proposal"], words, &["--file", &file]].concat();
        let made = self.change(self.agent.ask("kbp", label, &words))?;
        // 相手に届かない間の知らせには、確かめた時刻が入る。
        self.t.learn_stale(&made);
        let rev = made["data"]["items"][0]["rev"].to_string();
        Ok((first(&made, "proposal")?, rev))
    }

    /// 出した変更案を、利用者が採用する。
    pub(crate) fn accept(&self, label: &str, (on, rev): &(String, String)) -> Step<Call> {
        let words = ["proposal", "accept", &format!("{on}@1"), "--expect", rev];
        let ask = self.person.ask("kbp", label, &words).op(&self.t.id());
        ask.input(json!({})).run()
    }

    /// 採用が成功していなければ、続けられない。返すのは、できた知識の、版のない参照。
    pub(crate) fn accepted(&self, label: &str, made: &(String, String)) -> Step<String> {
        let reply = self.accept(label, made)?.succeeded()?.reply()?;
        self.t.learn_stale(&reply);
        first(&reply, "knowledge")
    }
}

/// 場所にある知識の全部と、変更案。
pub struct Adopted {
    /// 変更案を読んだ呼び出し。
    pub call: Call,
    /// 知識は、版ごとに `created`。変更案は、判断の記録ごとに、その結果と、取り消したか。
    pub left: Vec<(String, String)>,
    pub things: BTreeMap<String, Value>,
    /// `resolve` と `show` で、あるかないかの答えが違う知識。
    pub split: Vec<String>,
}

impl Person<'_> {
    /// `rev` は、変更案を出したときの更新番号。
    pub fn adopted(&self, label: &str, proposal: &str, rev: &str) -> Step<Adopted> {
        let found = self.export("kbp", &format!("{label}（書き出し）"))?;
        let found = refs(&found, "kbp:knowledge/");
        let asked: Vec<&String> = found.iter().collect();
        let shown = self.opened("kbp", label, "show", &asked)?;
        let resolved = self.opened("kbp", label, "resolve", &asked)?;
        let label = format!("{label}（変更案）");
        let words = ["proposal", "show", proposal];
        let call = self.ask("kbp", &label, &words).run()?;
        let item = call.whole()?["data"].clone();
        if item["ref"].as_str().map(bare) != Some(proposal) {
            return Err(format!("変更案を開けない: {item}"));
        }
        let mut left = decided(proposal, &item, rev)?;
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

/// 判断の記録の結果と、取り消したか。記録がないのに、状態か更新番号が、出したときと違えば、今の状態。
fn decided(proposal: &str, item: &Value, rev: &str) -> Step<Vec<(String, String)>> {
    let state = item["state"].as_str().unwrap_or("読めない");
    let same = state == "open" && rev.parse().is_ok_and(|rev: u64| item["rev"] == rev);
    let made = item["decisions"].as_array();
    let made = made.ok_or_else(|| format!("判断の記録がない: {item}"))?;
    let result = |one: &Value| {
        let result = one["result"].as_str().unwrap_or("読めない");
        let after = ["、取り消し済み", ""][usize::from(one["withdrawn"].is_null())];
        format!("{result}{after}")
    };
    let mut found: Vec<String> = made.iter().map(result).collect();
    if found.is_empty() && !same {
        found.push(format!("{state}、記録なし"));
    }
    let row = |what| (proposal.to_owned(), what);
    Ok(found.into_iter().map(row).collect())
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

/// 余分な版、二重の採用、記録のない変化は、見えるまま残る。
#[test]
fn extra_versions_and_doubled_decisions_are_seen() {
    let count = |item: Value| versions("k", &item).map(|rows| rows.len());
    assert_eq!(count(json!({"status": "ok", "current_version": 1})), Ok(1));
    assert_eq!(count(json!({"status": "ok", "current_version": 2})), Ok(2));
    assert_eq!(count(json!({"status": "not_found"})), Ok(0));
    assert!(count(json!({"status": "withheld"})).is_err());
    assert!(count(json!({"status": "ok"})).is_err());
    let told = |rev: u64, times: usize| {
        let made = vec![json!({"result": "accepted"}); times];
        let item = json!({"state": "open", "rev": rev, "decisions": made});
        let rows = decided("p", &item, "1").unwrap().into_iter();
        rows.map(|(_, what)| what).collect::<Vec<_>>()
    };
    assert!(told(1, 0).is_empty());
    assert_eq!(told(2, 0), ["open、記録なし"]);
    assert_eq!(told(2, 2), ["accepted", "accepted"]);
    let one = json!({"result": "accepted", "withdrawn": {"op": "x"}});
    let item = json!({"state": "returned", "rev": 3, "decisions": [one]});
    let rows = decided("p", &item, "1").unwrap();
    assert_eq!(rows[0].1, "accepted、取り消し済み");
}
