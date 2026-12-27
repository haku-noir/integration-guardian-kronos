//! 後から `all: deny` にした対象の `wmh changes`（IGK-4・5、約束の5章）。索引には、公開範囲、消した、状態、
//! 回答、受入の件が参照だけで返る。
//!
//! 件の数は約束にないので書かない。本人が同じ位置から読んだ件の数から、返るはずの参照の数を引く（どの件も、
//! 返るか、件数に入る）。

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::json;

use crate::actor::list;
use crate::indexing::index;
use crate::plan::Unguarded;
use crate::redact::erase;
use crate::scenario::{Draft, Scenario};
use crate::scenarios::Stage;
use crate::staging::{Row, World};
use crate::trial::{Call, Step, Trial};

/// 読み方と、確かめの分け。
#[derive(Clone, Copy, PartialEq)]
enum Read {
    /// 用意。読まない。
    No,
    /// 索引に、参照が返る件がある。
    Judged,
}

use Read::{Judged, No};

/// 変更、読み方、索引に返る件、AI向けに返る件。名前は [`World`] が対象に付けるもの。`redact` は消去。
type Change = (Row, Read, &'static [&'static str], &'static [&'static str]);

/// 目印でない、消す語。
const SECRET: &str = "架空の消す語の鶸萌黄";

#[rustfmt::skip]
const CHANGES: &[Change] = &[
    (("question ask", 'P', r#"{"kind": "decide", "to": "$admin$", "title": "MKqaT", "text": "MKqaX", "options": [{"label": "MKoa"}, {"label": "MKob"}]}"#, "QA"), No, &[], &[]),
    (("visibility $QA$", 'P', r#"{"ai": {"all": "deny"}}"#, ""), Judged, &["QA:visibility"], &["QA:visibility"]),
    (("question answer $QA$", 'P', r#"{"kind": "counter", "text": "MKback"}"#, ""), Judged, &["QA:answer"], &[]),
    (("question answer $QA$", 'P', r#"{"kind": "answer", "text": "MKans"}"#, ""), Judged, &["QA:answer"], &[]),
    (("question conclude $QA$ --expect %QA/rev%", 'P', r#"{"choice": 1, "text": "MKcon"}"#, ""), Judged, &["QA:state"], &[]),
    (("question ask", 'P', r#"{"kind": "decide", "to": "$admin$", "title": "MKqdT", "text": "MKqdX", "options": [{"label": "MKoa"}, {"label": "MKob"}]}"#, "QD"), No, &[], &[]),
    (("visibility $QD$", 'P', r#"{"ai": {"all": "deny"}}"#, ""), Judged, &["QD:visibility"], &["QD:visibility"]),
    (("question defer $QD$", 'P', r#"{"condition": "架空の条件", "reason": "MKdr"}"#, ""), Judged, &["QD:state"], &[]),
    (("question withdraw $QD$", 'P', r#"{"reason": "MKwd"}"#, ""), Judged, &["QD:state"], &[]),
    (("question reopen $QD$", 'P', r#"{"reason": "MKro"}"#, ""), Judged, &["QD:state"], &[]),
    // 差し戻す作業。
    (("task add", 'P', r#"{"title": "MKtaT", "purpose": "MKtaP 架空の消す語の鶸萌黄", "conditions": ["MKc"], "assignee": "$other$", "ready": true}"#, "TA"), No, &[], &[]),
    (("task take $TA$", 'O', "", ""), No, &[], &[]),
    (("run report $TA$", 'O', r#"{"result": "succeeded", "summary": "MKsum", "body": "MKbody"}"#, "RA"), No, &[], &[]),
    (("visibility $TA$ $RA$", 'P', r#"{"ai": {"all": "deny"}}"#, ""), Judged, &["TA:visibility", "RA:visibility"], &["TA:visibility", "RA:visibility"]),
    (("task return $TA$ --expect %TA/rev%", 'P', r#"{"reason": "MKret"}"#, ""), Judged, &["TA:state", "RA:acceptance"], &[]),
    // 受け入れて、訂正し、中止する作業。
    (("task add", 'P', r#"{"title": "MKtbT", "purpose": "架空の目的", "conditions": ["MKc"], "assignee": "$other$", "ready": true}"#, "TB"), No, &[], &[]),
    (("task take $TB$", 'O', "", ""), No, &[], &[]),
    (("run report $TB$", 'O', r#"{"result": "succeeded", "summary": "MKsum", "body": "MKbody"}"#, "RB"), No, &[], &[]),
    (("visibility $TB$ $RB$", 'P', r#"{"ai": {"all": "deny"}}"#, ""), Judged, &["TB:visibility", "RB:visibility"], &["TB:visibility", "RB:visibility"]),
    (("task accept $TB$ --expect %TB/rev%", 'P', r#"{"report": "$RB$", "note": "架空の注記"}"#, ""), Judged, &["TB:state", "RB:acceptance"], &[]),
    (("task correct $TB$", 'P', r#"{"reason": "MKcor"}"#, ""), Judged, &["TB:state", "RB:acceptance"], &[]),
    (("task cancel $TB$", 'P', r#"{"reason": "MKcan"}"#, ""), Judged, &["TB:state"], &[]),
    // 報告だけが送れない作業。受入で、開いた作業の状態はAI向けにも返る。
    (("task add", 'P', r#"{"title": "開いた作業", "purpose": "目的", "conditions": ["条件"], "assignee": "$other$", "ready": true}"#, "TC"), No, &[], &[]),
    (("task take $TC$", 'O', "", ""), No, &[], &[]),
    (("run report $TC$", 'O', r#"{"result": "succeeded", "summary": "MKsum", "body": "MKbody"}"#, "RC"), No, &[], &[]),
    (("visibility $RC$", 'P', r#"{"ai": {"all": "deny"}}"#, ""), Judged, &["RC:visibility"], &["RC:visibility"]),
    (("task accept $TC$ --expect %TC/rev%", 'P', r#"{"report": "$RC$"}"#, ""), Judged, &["TC:state", "RC:acceptance"], &["TC:state"]),
    (("goal add", 'P', r#"{"title": "MKgT", "criteria": [{"text": "MKcrit"}], "requester": "$admin$", "assignee": "$lead$"}"#, "GA"), No, &[], &[]),
    (("visibility $GA$", 'P', r#"{"ai": {"all": "deny"}}"#, ""), Judged, &["GA:visibility"], &["GA:visibility"]),
    (("goal start $GA$", 'P', "", ""), Judged, &["GA:state"], &[]),
    (("goal abandon $GA$", 'P', r#"{"reason": "MKaban"}"#, ""), Judged, &["GA:state"], &[]),
    (("doc add", 'P', r#"{"title": "MKdT", "body": "MKdB", "state": "current"}"#, "DA"), No, &[], &[]),
    (("visibility $DA$", 'P', r#"{"ai": {"all": "deny"}}"#, ""), Judged, &["DA:visibility"], &["DA:visibility"]),
    (("doc revise $DA$ --expect %DA/rev%", 'P', r#"{"state": "rejected", "note": "MKn"}"#, ""), Judged, &["DA:state"], &[]),
    // 消去。
    (("redact", 'P', "", ""), Judged, &["TA:redacted"], &["TA:redacted"]),
];

const JUDGED: &str = "判断の件の、索引への返り方が違う変更";
const FIELDS: &str = "索引の件にある、約束にない項目";
const TOLD: &str = "索引の返事にある目印";
const MISSING: &str = "本人の読み方で見つからない目印";

/// 台本の行で、索引の呼び出しを選ぶ印。
const BY_JUDGED: &str = "<判断を読む担当>";

/// 守りを外したときの、違いの値。
const LOST_JUDGED: &str = "\
    3[]1 4[]1 5[]1 8[]1 9[]1 10[]1 15[]2 20[]2 21[]2 22[]1 27[TC:state]1 30[]2 31[]1 34[]1";
/// 返った件と件数。行番号を付けて並べ、違いの値にする。
fn line(mut refs: Vec<String>, count: impl std::fmt::Display) -> String {
    refs.sort();
    format!("[{}]{count}", refs.join(" "))
}

/// 返った件と件数が、返るはずのものと違えば、その値を返す。約束にない項目と目印は、`odd` に集める。
fn differs(
    world: &World,
    call: &Call,
    total: usize,
    refs: &[&str],
    [fields, marks]: &mut [BTreeSet<String>; 2],
) -> Step<Option<String>> {
    // IDにも `MK` が出るので、目印の形（次が小文字）だけを拾う。
    static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new("MK[a-z]+").expect("目印の式"));
    let text = call.text();
    marks.extend(MARK.find_iter(&text).map(|mark| mark.as_str().to_owned()));
    let reply = call.reply()?;
    let mut told = Vec::new();
    for item in list(&reply["data"]["items"]) {
        let known = ["actor", "at", "hidden", "op", "ref", "source", "type"];
        let keys = item.as_object().into_iter().flat_map(|item| item.keys());
        let extra = keys.filter(|key| !known.contains(&key.as_str()));
        fields.extend(extra.cloned());
        let on = item["ref"].as_str().unwrap_or_default();
        // 名前を付けていない対象（実行）は、番号が毎回変わるので、種類だけにする。
        let mut name = world.planted.name(on);
        if name == on {
            name = on.split('/').next().unwrap_or_default().to_owned();
        }
        let hidden = match list(&item["hidden"]).next() {
            Some(_) => format!("（伏せた項目 {}、発端 {}）", item["hidden"], item["source"]),
            None => String::new(),
        };
        let kind = item["type"].as_str().unwrap_or_default();
        told.push(format!("{name}:{kind}{hidden}"));
    }
    let expected = refs.iter().map(|one| (*one).to_owned()).collect();
    let expected = line(expected, total as i64 - refs.len() as i64);
    let told = line(told, &reply["more"]["withheld"]);
    Ok((told != expected).then_some(told))
}

pub fn all() -> Vec<Scenario> {
    let rows = (1..).zip(CHANGES).filter(|(_, row)| row.1 == Judged);
    let judged: Vec<&'static str> = rows
        .map(|(n, _)| &*format!("索引の判断{n}").leak())
        .collect();
    let row = json!({"name": "判断の読みをAI向けにする", "product": "wmh", "contains": BY_JUDGED,
        "times": "all", "do": "rewrite_call", "env": {"set": {"WMH_FOR": "ai"}}});
    let unguarded = Unguarded::new("索引の読み手を、AI向けに替える").fault(&judged, row);
    let unguarded = unguarded.falls(JUDGED, LOST_JUDGED);
    let title = "`all: deny` の対象の判断の件は、索引に参照で届く";
    let draft: Draft = Scenario::draft("S4-index-denied", &["IGK-4", "IGK-5"], title);
    let draft = draft.uses(&["wmh"]);
    let draft = draft.checks(&[JUDGED, FIELDS, TOLD, MISSING]);
    vec![draft.unguarded(unguarded).steps(steps)]
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, false)?;
    let mut world = World::new(&stage, "wmh", "QA");
    let add = |name: &str, kind: &str| {
        let ask = stage.person.ask("wmh", name, &["actor", "add"]);
        let reply = stage.change(ask.input(json!({"name": name, "kind": kind})))?;
        crate::sends::first(&reply, "actor")
    };
    world.set("lead", &stage.lead);
    world.set("admin", &stage.admin);
    world.set("other", &add("別の担当", "agent")?);
    let judge = add("判断を読む自動処理", "automation")?;
    t.mark(BY_JUDGED, Some(&judge))?;
    let mut wrong: Vec<String> = Vec::new();
    let mut odd: [BTreeSet<String>; 2] = Default::default();
    let mut last = None;
    for (n, (row, read, index_refs, _)) in (1..).zip(CHANGES) {
        if *read == No {
            world.lay(std::slice::from_ref(row))?;
            continue;
        }
        let since = stage.person.position(&format!("位置{n}"))?;
        if row.0 == "redact" {
            erase(&stage, "消す", &[], SECRET)?.succeeded()?;
        } else {
            world.lay(std::slice::from_ref(row))?;
        }
        let words = ["changes", "--after", &since];
        let own = stage.person.ask("wmh", &format!("本人{n}"), &words);
        let total = list(&own.run()?.whole()?["data"]["items"]).count();
        let call = index(t, &judge, "wmh", &format!("索引の判断{n}"), &words).run()?;
        let seen = differs(&world, &call, total, index_refs, &mut odd)?;
        wrong.extend(seen.map(|seen| format!("{n}{seen}")));
        last = Some(call);
    }
    let last = last.ok_or("読み方がない")?;
    t.check(JUDGED, &last, wrong.join(" "), "");
    let [fields, marks] = odd;
    t.check(FIELDS, &last, json!(fields), json!([]));
    t.check(TOLD, &last, json!(marks), json!([]));
    t.check(MISSING, &last, world.missing()?, json!([]));
    Ok(())
}
