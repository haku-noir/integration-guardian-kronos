//! 10の担当が、同時に2製品を使う場面（S10）。WMHへの起票と、KBPへの投入を行う。
//!
//! 終わる順番と `busy` の回数が毎回変わり、`changes` の並びも変わるので、2回の比べに合わない。だから、
//! 決まった回数だけ繰り返す。守りを外した流れは作らず、合格の記録にも入れない。
//!
//! 半分は、製品の初めの設定のまま流す。残りは、鍵を待たない設定にして、本物の `busy` を必ず起こす。

use std::collections::BTreeMap;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::actor::{Agent, Person, list};
use crate::calls;
use crate::init::PAIR;
use crate::plan::Unguarded;
use crate::restore::text;
use crate::scenario::Scenario;
use crate::scenarios::{Stage, made};
use crate::sends::answer;
use crate::settings::Settings;
use crate::suite;
use crate::trial::{Step, Trial};
use crate::verdict::Outcome;
use crate::wmh::bare;

const WORK: [&str; 2] = ["起票", "投入"];
/// 送り直してよい断り（約束の1章）。
///
/// `unavailable` は、KBPが担当を尋ねたWMHが、`busy` と答えたときに出る。
const AGAIN: [&str; 2] = ["busy", "unavailable"];
/// 初めの3つ（同時に動いた数と、断られた回数）は、結果に残すだけで、値の合否には使わない。断られた回数は、
/// WMHへの起票、KBPへの投入の順。
const CHECKS: [&str; 7] = [
    "同時", AGAIN[0], AGAIN[1], "答え", "changes", "起票", "投入",
];
/// 1つの呼び出しを送り直す上限。
const LIMIT: Duration = Duration::from_secs(60);
/// 同時に動いたのがこれより少なければ、混み合いを見ていない。
const CROWDED: usize = 5;

/// 2つの設定で、合わせて `times` 回繰り返す。結果は、最も悪いものを取る。1回も流さない設定があれば、無効。
pub fn crowd(settings: &Settings, id: &str, times: usize) -> (Outcome, Value) {
    let (usual, usual_told) = turns(settings, id, false, times / 2);
    let (hurried, hurried_told) = turns(settings, id, true, times - times / 2);
    let told = json!({"times": times, "初めの設定": usual_told, "鍵を待たない設定": hurried_told});
    (usual.max(hurried), told)
}

/// `hurried` なら、鍵を待たない設定にする。
fn turns(settings: &Settings, id: &str, hurried: bool, times: usize) -> (Outcome, Value) {
    let name = ["S10-crowd", "S10-crowd-busy"][usize::from(hurried)];
    let mut draft = Scenario::draft(name, &["IGK-3"], "10の担当が、同時に2製品を使う");
    for (kind, op) in ["task add", "capture"].into_iter().enumerate() {
        // 台本の行の `at` は、動かない文字列だけを受ける。1回の実行に20個なので、返さない。
        let at = (0..10).map(|n| &*format!("{}{n}", WORK[kind]).leak());
        let at: Vec<&str> = at.collect();
        let row = json!({"name": WORK[kind], "product": PAIR[kind], "op": op, "do": "gate",
                         "when": "call", "times": 10});
        draft = draft.fault(&at, row);
    }
    let draft = draft.uses(&PAIR).checks(&CHECKS);
    let scenario = draft.unguarded(Unguarded::new(""));
    let scenario = scenario.steps(move |t| one_turn(t, hurried));
    let (outcome, turns) = suite::repeat(settings, id, &scenario, times);
    let sum = |name: &str| -> u64 {
        let checks = turns.iter().flat_map(|turn| list(&turn["checks"]));
        let counts = checks.filter(|check| check["name"] == *name);
        let counts = counts.flat_map(|check| list(&check["observed"]));
        counts.filter_map(Value::as_u64).sum()
    };
    let told = json!({"times": times, AGAIN[0]: sum(AGAIN[0]), AGAIN[1]: sum(AGAIN[1]),
                      "turns": turns});
    (outcome, told)
}

fn one_turn(t: &Trial, hurried: bool) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let person = &stage.person;
    let mut agents: Vec<(String, Agent)> = Vec::new();
    for n in 0..10 {
        let ask = person.ask("wmh", &format!("担当{n}"), &["actor", "add"]);
        let ask = ask.input(json!({"name": format!("架空の担当{n}"), "kind": "agent"}));
        let actor = text(&made(&stage.change(ask)?))?;
        agents.push((actor.clone(), t.agent("claude", &actor)?));
    }
    let ops: Vec<String> = (0..20).map(|_| t.id()).collect();
    let words = |what: &str, n: usize| format!("架空の{what}{n}");
    let ask = |kind: usize, n: usize, label: &str| {
        let (op, input): (&[&str], Value) = match kind {
            0 => (
                &["task", "add"],
                json!({"title": words("作業", n), "purpose": words("目的", n)}),
            ),
            _ => (&["capture"], json!({"body": words("気づき", n)})),
        };
        let ask = agents[n].1.ask(PAIR[kind], label, op);
        ask.op(&ops[kind * 10 + n]).input(input)
    };
    if hurried {
        t.place.no_waiting()?;
    }
    let since = person.position("初めの位置")?;
    let actors = actors(person)?;

    // 半分ずつ、起票と投入に分かれ、次に入れ替わる。台本でそろえてから、一度に放す。
    let (mut replies, mut most) = (vec![Value::Null; 20], Vec::new());
    for wave in 0..2 {
        let kind = |n: usize| (n / 5 + wave) % 2;
        let start = |n| ask(kind(n), n, &format!("{}{n}", WORK[kind(n)])).start();
        let started = (0..10).map(start).collect::<Step<Vec<_>>>()?;
        for (n, one) in started.iter().enumerate() {
            one.reach(WORK[kind(n)])?;
        }
        for (n, one) in started.iter().enumerate() {
            one.release(WORK[kind(n)])?;
        }
        // 始まりの記録は、そろうのを待つ前のもの。だから、全部を放した時に、終わりの記録がまだ
        // なかった数で見る。
        let released = calls::rows(&t.place.records())?.len();
        let mut together = 0;
        for (n, one) in started.into_iter().enumerate() {
            let call = one.finish()?;
            replies[kind(n) * 10 + n] = call.reply()?;
            together += usize::from(call.ended_at >= released);
        }
        most.push(together);
    }
    // 送り直しは、台本でそろえる呼び出しに混ざらないように、全部を放した後に行う。
    let mut refused = [[0; 2]; 2];
    for (index, reply) in replies.iter_mut().enumerate() {
        let (kind, n) = (index / 10, index % 10);
        let counts = again(reply, LIMIT, |turn| {
            let label = format!("{}{n}（送り直し{turn}）", WORK[kind]);
            ask(kind, n, &label).run()?.reply()
        })?;
        for (code, count) in counts.into_iter().enumerate() {
            refused[code][kind] += count;
        }
    }
    let answers: Vec<Value> = replies.iter().map(answer).collect();
    // どの値も担当ごとに違うので、値から担当の番号を引く。入れ替われば、1行に違う番号が並ぶ。
    let mut owner: BTreeMap<String, usize> = BTreeMap::new();
    for n in 0..10 {
        let own = ["作業", "目的", "気づき"].map(|what| words(what, n));
        let own = own.into_iter().chain([agents[n].0.clone(), ops[n].clone()]);
        let refs = [&replies[n], &replies[n + 10]].map(|reply| text(&made(reply)));
        let refs = refs.iter().flatten().map(|r| bare(r).to_owned());
        owner.extend(own.chain(refs).map(|value| (value, n)));
    }
    let row = |item: &Value, at: &[&str]| owners(&owner, item, at);
    let log = person.log("残ったもの", &since, &actors)?;
    let changes = log.events.iter().map(|e| json!([e.op, e.on]));
    let changes = changes.map(|event| row(&event, &["/0", "/1"]));
    let at = ["/title", "/detail/purpose", "/detail/created_by", "/ref"];
    let tasks = log.things.values().map(|task| row(task, &at));
    let entries = person.entries("残った投入", &agents[0].1.source())?;
    let refs = entries.saved.keys().map(String::as_str);
    let show: Vec<&str> = ["show"].into_iter().chain(refs).collect();
    let show = person.ask("kbp", "投入を読む", &show).run()?;
    let shown = show.whole()?["data"]["items"].clone();
    let at = ["/detail/body", "/detail/created_by", "/ref"];
    let entries = list(&shown).map(|entry| row(entry, &at));

    t.check(CHECKS[0], &show, json!(most), json!(most));
    for (name, counts) in AGAIN.iter().zip(refused) {
        t.check(name, &show, json!(counts), json!(counts));
    }
    t.check(CHECKS[3], &show, answers, vec!["ok"; 20]);
    t.check(CHECKS[4], &log.call, sorted(changes), each(2));
    t.check(CHECKS[5], &log.call, sorted(tasks), each(4));
    t.check(CHECKS[6], &show, sorted(entries), each(3));
    if hurried && refused[0].contains(&0) {
        return Err(format!(
            "本物の `busy` が出ない製品がある。送り直しを見ていない: {:?}",
            refused[0]
        ));
    }
    if most.iter().any(|&count| count < CROWDED) {
        return Err(format!("混み合いを見ていない。同時に動いた数は {most:?}"));
    }
    Ok(())
}

/// 今ある担当の全部。
pub(crate) fn actors(person: &Person) -> Step<Vec<String>> {
    let actors = person.ask("wmh", "担当の一覧", &["actor", "list"]).run()?;
    let actors = actors.whole()?["data"]["items"].clone();
    list(&actors).map(|one| text(&one["ref"])).collect()
}

/// `at` にある値の、担当の番号。どの担当のものでもなければ `null`。
fn owners(owner: &BTreeMap<String, usize>, item: &Value, at: &[&str]) -> Value {
    let of = |at: &&str| owner.get(bare(item.pointer(at)?.as_str()?));
    json!(at.iter().map(of).collect::<Vec<_>>())
}

fn sorted(rows: impl Iterator<Item = Value>) -> Value {
    let mut rows: Vec<Value> = rows.collect();
    rows.sort_by_cached_key(Value::to_string);
    json!(rows)
}

/// 10人分が1つずつ、`width` 個の値がどれも同じ担当のもの。
fn each(width: usize) -> Value {
    (0..10).map(|n| json!(vec![n; width])).collect()
}

/// 送り直してよい断りの間、上限まで送り直す。[`AGAIN`] ごとの、断られた回数を返す。
fn again(
    reply: &mut Value,
    limit: Duration,
    mut send: impl FnMut(usize) -> Step<Value>,
) -> Step<[usize; 2]> {
    let (until, mut counts) = (Instant::now() + limit, [0; 2]);
    while let Some(code) = AGAIN.iter().position(|code| answer(reply) == *code) {
        counts[code] += 1;
        if Instant::now() >= until {
            break;
        }
        thread::sleep(Duration::from_millis(100));
        *reply = send(counts.iter().sum())?;
    }
    Ok(counts)
}

/// 入れ替わり、欠け、二重、知らないものは、どれも10人分の並びと違う。
#[test]
fn only_one_whole_set_for_each_agent_passes() {
    let owner: BTreeMap<String, usize> = (0..10).map(|n| (n.to_string(), n)).collect();
    let rows = |left: &[[usize; 2]]| {
        let item = |one: &[usize; 2]| json!(one.map(|n| n.to_string()));
        sorted(
            left.iter()
                .map(|one| owners(&owner, &item(one), &["/0", "/1"])),
        )
    };
    let good: Vec<[usize; 2]> = (0..10).map(|n| [n, n]).collect();
    assert_eq!(rows(&good), each(2));
    assert_ne!(rows(&good[1..]), each(2));
    for (at, wrong) in [(1..1, [3, 3]), (0..1, [0, 1]), (0..1, [10, 0])] {
        let mut left = good.clone();
        left.splice(at, [wrong]);
        assert_ne!(rows(&left), each(2), "{wrong:?}");
    }
}

#[test]
fn busy_is_sent_again_until_the_limit() {
    let run = |mut reply: Value, limit| {
        let count = again(&mut reply, limit, |_| Ok(json!({"ok": true}))).unwrap();
        (answer(&reply), count)
    };
    let refused = |code: &str| json!({"ok": false, "error": {"code": code}});
    let busy = refused("busy");
    assert_eq!(run(json!({"ok": true}), LIMIT), (json!("ok"), [0, 0]));
    assert_eq!(run(busy.clone(), LIMIT), (json!("ok"), [1, 0]));
    assert_eq!(run(refused("unavailable"), LIMIT), (json!("ok"), [0, 1]));
    let other = (json!("not_found"), [0, 0]);
    assert_eq!(run(refused("not_found"), LIMIT), other);
    // 上限を過ぎれば `busy` のまま終わり、okでない答えとして不合格になる。
    assert_eq!(run(busy, Duration::ZERO), (json!("busy"), [1, 0]));
}
