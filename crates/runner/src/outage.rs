//! KBPが、操作する人をWMHに確かめるシナリオ（S6、約束の3章）。違うのは、投入する担当と答えだけ。
//!
//! WMHは、KBPからの呼び出しを中継役が止めることで、止まったことにする。止めるのは投入の間だけ。
//! 残ったものは戻してから数える。書き出しもWMHに尋ねることがあり、投入が尋ねた証拠と混ざるため。
//!
//! 止めた間に受け付けた投入を、戻した後に送り直すと、`warnings` が変わる。約束の「最初と同じ結果」
//! が `warnings` を含むかは決まっていないので、ここでは見ない。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::actor::list;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::{Stage, made};
use crate::sends::answer;
use crate::trial::{Step, Trial};

/// 台本の印。
const STOP: &str = "<止めるWMH>";
const WHO: &str = "<替える担当>";
const CHECKS: [&str; 4] = ["投入の答え", "WMHに尋ねた", "残った投入", "WMHへ通る"];

/// 投入の答え。記号、終了コード、`warnings` の記号。
type Told = (&'static str, i64, &'static [&'static str]);
const OK: Told = ("ok", 0, &[]);
const STALE: Told = ("ok", 0, &["stale_source"]);
const UNSURE: Told = ("unavailable", 3, &[]);
const RETIRED: Told = ("not_permitted", 1, &[]);
const UNKNOWN: Told = ("not_found", 1, &[]);

/// 担当。並びは、`play` の `agents` のとおり。
#[derive(Clone, Copy)]
enum Who {
    Lead,
    /// WMHにいて、まだ投入していない担当。
    Other,
    Nobody,
}

/// 1回の投入。名前、本文（同じ本文は、同じ操作IDで送り直す）、担当、WMHを止めるか、守りありと
/// 守りを外したときの答え。
type Put = (&'static str, &'static str, Who, bool, [Told; 2]);

pub fn all() -> Vec<Scenario> {
    use Who::{Lead, Nobody, Other};
    let first = ("初め", "初め", Lead, false, [OK, OK]);
    let down = |who, told| ("止めた間", "止めた間", who, true, told);
    let again = ("送り直し", "止めた間", Other, false, [OK, OK]);
    let ended = ("終えた後", "終えた後", Lead, false, [RETIRED, OK]);
    let nobody = ("投入", "投入", Nobody, false, [UNKNOWN, OK]);
    let both: &[_] = &["IGK-3", "IGK-8"];
    let new = "WMHが止まっている間に、まだ確かめていない担当が投入し、戻ってから送り直す";
    let known = "WMHが止まっている間に、前に確かめた担当が投入する";
    let retired = "活動を終えた担当が、WMHの動いている間と、止まっている間に投入する";
    let unknown = "WMHにいない担当が投入する";
    let puts = vec![first, down(Other, [UNSURE, STALE]), again];
    let new = scenario("S6-wmh-down-new", both, new, puts, Some(Lead));
    let puts = vec![first, down(Lead, [STALE, UNSURE])];
    let known = scenario("S6-wmh-down-known", both, known, puts, Some(Other));
    let puts = vec![first, ended, down(Lead, [RETIRED, STALE])];
    let retired = scenario("S6-wmh-down-retired", &both[1..], retired, puts, None);
    let puts = vec![nobody];
    let unknown = scenario("S6-actor-unknown", &both[1..], unknown, puts, Some(Lead));
    vec![new, known, retired, unknown]
}

/// 守りを外すと、答えの変わる投入から後の担当が `to` に替わる。`None` なら、活動を終えさせない。
fn scenario(
    id: &'static str,
    rules: &[&'static str],
    title: &'static str,
    puts: Vec<Put>,
    to: Option<Who>,
) -> Scenario {
    let from = puts.iter().take_while(|put| put.4[0] == put.4[1]).count();
    let at: Vec<&str> = puts[from..].iter().map(|put| put.0).collect();
    let swap = json!({"name": "担当を替える", "product": "kbp", "op": "capture", "nth": from + 1,
                      "times": at.len(), "do": "rewrite_call", "env": {"set": {"KBP_ACTOR": WHO}}});
    let keep =
        json!({"name": "終えさせない", "product": "wmh", "op": "actor edit", "do": "stop_before"});
    let unguarded = match to {
        Some(_) => Unguarded::new("投入の担当を、別の担当に替える").fault(&at, swap),
        None => Unguarded::new("担当の活動を終えさせない").fault(&["活動を終える"], keep),
    };
    let [answers, _, left] = expected(&puts, 1);
    let unguarded = unguarded.falls(CHECKS[0], answers).falls(CHECKS[2], left);
    let mut draft = Scenario::draft(id, rules, title).uses(&["wmh", "kbp"]);
    if puts.iter().any(|put| put.3) {
        // 製品どうしの呼び出しは、必ず領域を示す（約束の1章）ので、`--space` で全部止まる。
        let row = json!({"name": "WMHを止める", "product": "wmh", "contains": STOP,
                         "do": "stop_before", "times": "all"});
        draft = draft.fault(&[BY_PRODUCT], row);
    }
    let guarded = draft.checks(&CHECKS).unguarded(unguarded);
    guarded.steps(move |t| play(t, &puts, to))
}

/// 投入の答え、WMHに尋ねた結果、残る投入の本文。受け付けたものだけが、1つずつ残る。
fn expected(puts: &[Put], side: usize) -> [Value; 3] {
    let [mut answers, mut asked, mut left] = [(); 3].map(|()| json!({}));
    let mut kept = BTreeSet::new();
    for (index, (name, body, _, down, told)) in puts.iter().enumerate() {
        answers[*name] = json!(told[side]);
        asked[*name] = json!([if *down { "止めた" } else { "届いた" }]);
        if told[side].0 == "ok" {
            kept.insert(*body);
        }
        if *down || index + 1 == puts.len() {
            left[*name] = json!(kept);
        }
    }
    [answers, asked, left]
}

fn play(t: &Trial, puts: &[Put], to: Option<Who>) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let Stage { person, lead, .. } = &stage;
    let add = person.ask("wmh", "もう1つの担当", &["actor", "add"]);
    let other = made(&stage.change(add.input(json!({"name": "別の担当", "kind": "agent"})))?);
    let refs = [lead.clone(), other.as_str().unwrap_or_default().to_owned()];
    let nobody = t.agent("claude", &format!("wmh:actor/{}", t.id()))?;
    let agents = [&stage.agent, &t.agent("claude", &refs[1])?, &nobody];
    if let Some(to) = to {
        t.mark(WHO, Some(&refs[to as usize]))?;
    }
    let mut ops = BTreeMap::new();
    let [mut answers, mut asked, mut left] = [(); 3].map(|()| json!({}));
    let mut last = None;
    for (index, (name, body, who, down, _)) in puts.iter().enumerate() {
        if *name == "終えた後" {
            let ask = person.ask("wmh", "活動を終える", &["actor", "edit", lead]);
            let ended = ask.op(&t.id()).input(json!({"state": "retired"})).run()?;
            // 台本で止めたときは、返事がない。
            if ended.reply().is_ok() {
                ended.succeeded()?;
            }
        }
        if *down {
            t.mark(STOP, Some("--space"))?;
        }
        let op = ops.entry(body).or_insert_with(|| t.id());
        let ask = agents[*who as usize].ask("kbp", name, &["capture"]).op(op);
        let call = ask.input(json!({ "body": body })).run()?;
        let reply = call.reply()?;
        t.learn_stale(&reply);
        let warnings: Vec<&Value> = list(&reply["warnings"]).map(|w| &w["code"]).collect();
        answers[*name] = json!([answer(&reply), call.exit(), warnings]);
        asked[*name] = t.asked(&call, "wmh")?;
        if *down {
            t.mark(STOP, None)?;
        }
        // 数えるのは、止めたWMHを戻した後と、終わり。
        if *down || index + 1 == puts.len() {
            // 二重になれば、同じ本文が2つ並ぶ。
            let entries = person.entries(&format!("{name}の後"), &stage.agent.source())?;
            let mut bodies: Vec<_> = entries.saved.values().map(|(body, _)| body).collect();
            bodies.sort();
            left[*name] = json!(bodies);
        }
        last = Some(call);
    }
    let call = last.ok_or("投入がない")?;
    let [told, reached, kept] = expected(puts, 0);
    t.check(CHECKS[0], &call, answers, told);
    t.check(CHECKS[1], &call, asked, reached);
    t.check(CHECKS[2], &call, left, kept);
    let back = person.ask("wmh", "通るか", &["resolve", lead]).run()?;
    t.check(CHECKS[3], &back, back.exit(), 0);
    Ok(())
}
