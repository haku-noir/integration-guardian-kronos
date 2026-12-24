//! KBPが、操作する人をWMHに確かめるシナリオ（S6とS9、約束の3章）。違うのは、投入する担当と答えだけ。
//!
//! WMHは、KBPからの呼び出しを中継役が止めることで、止まったことにする。止めるのは投入の間だけ。
//! 約束の版が合わない場面も同じ手順で、止める代わりに、別の版を名乗らせる（[`crate::versions`]）。
//! 残ったものは戻してから数える。書き出しもWMHに尋ねることがあり、投入が尋ねた証拠と混ざるため。
//!
//! 止めた間に受け付けた投入を、戻した後に送り直すと、`warnings` は変わってよい（約束の3章。
//! 最初と同じにするのは、成功か断りかと `data`）。ここでは見ない。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::actor::list;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::{Stage, made};
use crate::sends::answer;
use crate::trial::{Step, Trial};
use crate::versions::{NEW, OLD, REFUSED, Version, to_update, turn, turned, unturned};

/// 台本の印。
const STOP: &str = "<止めるWMH>";
const WHO: &str = "<替える担当>";
const CHECKS: [&str; 5] = [
    "投入の答え",
    "WMHに尋ねた",
    "残った投入",
    "WMHへ通る",
    "更新する製品",
];

/// 投入の答え。記号、終了コード、`warnings` の記号。
type Told = (&'static str, i64, &'static [&'static str]);
const OK: Told = ("ok", 0, &[]);
const STALE: Told = ("ok", 0, &["stale_source"]);
/// 版が合わなければ、尋ねられないときの `stale_source` ではなく、これを付ける（`KBP-IO.md`）。
const MISMATCH: Told = ("ok", 0, &["product_mismatch"]);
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

/// 投入の間の、WMHの様子。
#[derive(Clone, Copy, PartialEq)]
enum Wmh {
    Up,
    Down,
    /// 合わない版を名乗る。
    Says(Version),
}

impl Wmh {
    /// 投入の前に `on` で始め、後に戻す。
    fn set(self, t: &Trial, on: bool) -> Step<()> {
        match self {
            Wmh::Up => Ok(()),
            Wmh::Down => t.mark(STOP, on.then_some("--space")),
            Wmh::Says(version) => turn(t, on.then_some(version)),
        }
    }
}

/// 1回の投入。名前、本文（同じ本文は、同じ操作IDで送り直す）、担当、WMHの様子、守りありと
/// 守りを外したときの答え。
type Put = (&'static str, &'static str, Who, Wmh, [Told; 2]);

/// 守りの外し方。
#[derive(Clone, Copy)]
enum Off {
    /// 答えの変わる投入から後の担当を、替える。
    Swap(Who),
    /// 担当の活動を終えさせない。
    Keep,
    /// WMHの版を替えない。
    Same,
}

pub fn all() -> Vec<Scenario> {
    use Off::{Keep, Same, Swap};
    use Who::{Lead, Nobody, Other};
    use Wmh::{Down, Says, Up};
    let first = ("初め", "初め", Lead, Up, [OK, OK]);
    let down = |who, told| ("止めた間", "止めた間", who, Down, told);
    let again = ("送り直し", "止めた間", Other, Up, [OK, OK]);
    let ended = ("終えた後", "終えた後", Lead, Up, [RETIRED, OK]);
    let nobody = ("投入", "投入", Nobody, Up, [UNKNOWN, OK]);
    let both: &[_] = &["IGK-3", "IGK-8"];
    let new = "WMHが止まっている間に、まだ確かめていない担当が投入し、戻ってから送り直す";
    let known = "WMHが止まっている間に、前に確かめた担当が投入する";
    let retired = "活動を終えた担当が、WMHの動いている間と、止まっている間に投入する";
    let unknown = "WMHにいない担当が投入する";
    let puts = vec![first, down(Other, [UNSURE, STALE]), again];
    let new = scenario("S6-wmh-down-new", both, new, puts, false, Swap(Lead));
    let puts = vec![first, down(Lead, [STALE, UNSURE])];
    let known = scenario("S6-wmh-down-known", both, known, puts, false, Swap(Other));
    let puts = vec![first, ended, down(Lead, [RETIRED, STALE])];
    let retired = scenario("S6-wmh-down-retired", &both[1..], retired, puts, true, Keep);
    let puts = vec![nobody];
    let unknown = scenario(
        "S6-actor-unknown",
        &both[1..],
        unknown,
        puts,
        false,
        Swap(Lead),
    );

    // 版が替わる前に、WMHで活動を終えさせる。KBPはそれを知らないので、覚えた状態で受け付ける。
    // 合わない版の返事を読んでしまえば、断る。
    let told = [MISMATCH, RETIRED];
    let puts = vec![
        first,
        ("古い版", "古い版", Lead, Says(OLD), told),
        ("新しい版", "新しい版", Lead, Says(NEW), told),
        ("戻った後", "戻った後", Lead, Up, [RETIRED; 2]),
    ];
    let version = "WMHが対応しない版に替わった後に、前に確かめた担当が投入する";
    let version = scenario("S9-known", &["IGK-10"], version, puts, true, Same);

    // 断っている間は何も残らず、戻れば、同じ操作IDで通る。
    let told = [(REFUSED.0, REFUSED.1, &[][..]), OK];
    let puts = vec![
        first,
        ("古い版", "合わない間", Other, Says(OLD), told),
        ("新しい版", "合わない間", Other, Says(NEW), told),
        ("戻った後", "合わない間", Other, Up, [OK, OK]),
    ];
    let title =
        "WMHが対応しない版に替わった後に、まだ確かめていない担当が投入し、戻ってから送り直す";
    let fresh = scenario("S9-new", &["IGK-10"], title, puts, false, Same);
    vec![new, known, retired, unknown, version, fresh]
}

/// `ends` なら、初めの投入の後に、担当の活動を終えさせる。
fn scenario(
    id: &'static str,
    rules: &[&'static str],
    title: &'static str,
    puts: Vec<Put>,
    ends: bool,
    off: Off,
) -> Scenario {
    let from = puts.iter().take_while(|put| put.4[0] == put.4[1]).count();
    let at: Vec<&str> = puts[from..].iter().map(|put| put.0).collect();
    let says: Vec<&str> = puts.iter().filter(says).map(|put| put.0).collect();
    let swap = json!({"name": "担当を替える", "product": "kbp", "op": "capture", "nth": from + 1,
                      "times": at.len(), "do": "rewrite_call", "env": {"set": {"KBP_ACTOR": WHO}}});
    let keep =
        json!({"name": "終えさせない", "product": "wmh", "op": "actor edit", "do": "stop_before"});
    let unguarded = match off {
        Off::Swap(_) => Unguarded::new("投入の担当を、別の担当に替える").fault(&at, swap),
        Off::Keep => Unguarded::new("担当の活動を終えさせない").fault(&["活動を終える"], keep),
        Off::Same => unturned("capture", from + 1, &says),
    };
    let [answers, _, left, update] = expected(&puts, 1);
    let mut unguarded = unguarded.falls(CHECKS[0], answers).falls(CHECKS[2], left);
    let mut draft = Scenario::draft(id, rules, title).uses(&["wmh", "kbp"]);
    if puts.iter().any(|put| put.3 == Wmh::Down) {
        // 製品どうしの呼び出しは、必ず領域を示す（約束の1章）ので、`--space` で全部止まる。
        let row = json!({"name": "WMHを止める", "product": "wmh", "contains": STOP,
                         "do": "stop_before", "times": "all"});
        draft = draft.fault(&[BY_PRODUCT], row);
    }
    if !says.is_empty() {
        draft = turned(draft);
        unguarded = unguarded.falls(CHECKS[4], update);
    }
    let checks = &CHECKS[..4 + usize::from(!says.is_empty())];
    let guarded = draft.checks(checks).unguarded(unguarded);
    guarded.steps(move |t| play(t, &puts, ends, off))
}

fn says(put: &&Put) -> bool {
    matches!(put.3, Wmh::Says(_))
}

/// 投入の答え、WMHに尋ねた結果、残る投入の本文、更新する製品。受け付けたものだけが、1つずつ残る。
fn expected(puts: &[Put], side: usize) -> [Value; 4] {
    let [mut answers, mut asked, mut left, mut update] = [(); 4].map(|()| json!({}));
    let mut kept = BTreeSet::new();
    for (index, (name, body, _, wmh, told)) in puts.iter().enumerate() {
        answers[*name] = json!(told[side]);
        let reached = ["届いた", "止めた"][usize::from(*wmh == Wmh::Down)];
        asked[*name] = json!([reached]);
        update[*name] = match wmh {
            Wmh::Says((_, old)) if side == 0 => json!([old]),
            _ => json!([]),
        };
        if told[side].0 == "ok" {
            kept.insert(*body);
        }
        if *wmh != Wmh::Up || index + 1 == puts.len() {
            left[*name] = json!(kept);
        }
    }
    [answers, asked, left, update]
}

fn play(t: &Trial, puts: &[Put], ends: bool, off: Off) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let Stage { person, lead, .. } = &stage;
    let add = person.ask("wmh", "もう1つの担当", &["actor", "add"]);
    let other = made(&stage.change(add.input(json!({"name": "別の担当", "kind": "agent"})))?);
    let refs = [lead.clone(), other.as_str().unwrap_or_default().to_owned()];
    let nobody = t.agent("claude", &format!("wmh:actor/{}", t.id()))?;
    let agents = [&stage.agent, &t.agent("claude", &refs[1])?, &nobody];
    if let Off::Swap(to) = off {
        t.mark(WHO, Some(&refs[to as usize]))?;
    }
    let mut ops = BTreeMap::new();
    let [mut answers, mut asked, mut left, mut update] = [(); 4].map(|()| json!({}));
    let mut last = None;
    for (index, (name, body, who, wmh, _)) in puts.iter().enumerate() {
        if ends && index == 1 {
            let ask = person.ask("wmh", "活動を終える", &["actor", "edit", lead]);
            let ended = ask.op(&t.id()).input(json!({"state": "retired"})).run()?;
            // 台本で止めたときは、返事がない。
            if ended.reply().is_ok() {
                ended.succeeded()?;
            }
        }
        wmh.set(t, true)?;
        let op = ops.entry(body).or_insert_with(|| t.id());
        let ask = agents[*who as usize].ask("kbp", name, &["capture"]).op(op);
        let call = ask.input(json!({ "body": body })).run()?;
        let reply = call.reply()?;
        t.learn_stale(&reply);
        let warnings: Vec<&Value> = list(&reply["warnings"]).map(|w| &w["code"]).collect();
        answers[*name] = json!([answer(&reply), call.exit(), warnings]);
        asked[*name] = t.asked(&call, "wmh")?;
        update[*name] = to_update(&reply);
        wmh.set(t, false)?;
        // 数えるのは、WMHを戻した後と、終わり。
        if *wmh != Wmh::Up || index + 1 == puts.len() {
            // 二重になれば、同じ本文が2つ並ぶ。
            let entries = person.entries(&format!("{name}の後"), &stage.agent.source())?;
            let mut bodies: Vec<_> = entries.saved.values().map(|(body, _)| body).collect();
            bodies.sort();
            left[*name] = json!(bodies);
        }
        last = Some(call);
    }
    let call = last.ok_or("投入がない")?;
    let [told, reached, kept, old] = expected(puts, 0);
    t.check(CHECKS[0], &call, answers, told);
    t.check(CHECKS[1], &call, asked, reached);
    t.check(CHECKS[2], &call, left, kept);
    if puts.iter().any(|put| says(&put)) {
        t.check(CHECKS[4], &call, update, old);
    }
    let back = person.ask("wmh", "通るか", &["resolve", lead]).run()?;
    t.check(CHECKS[3], &back, back.exit(), 0);
    Ok(())
}
