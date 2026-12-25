//! 送れないものが、見える知識に矛盾や反例を結んでも、分からないか（S4、IGK-4、約束の4章「結び付きは、どちらの
//! 側から結んだかで分ける」）。
//!
//! 結ぶ前と後で、`codex` への返事の全体を、`rev` のほかで比べる。守りを外すと、読む相手が、送れるプロバイダに
//! 替わる。`links` の件数は、残る限界なので見ない。
//!
//! 矛盾と反例の書き方は、KBPの設計（`docs/detail.md` の4章）から読んだ。

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::actor::{Agent, SPACE, list};
use crate::adoption::{DRAFT, retired};
use crate::collections::deny;
use crate::plan::{Allowed, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{proposing, sourcing};
use crate::trial::{Call, Step, Trial};

/// 送れないものを結んだ後の、`codex` の呼び出しにだけ当たるように、替える印。
const AFTER: &str = "<結んだ後>";
/// 前の段に重ねて、順に行う。
#[rustfmt::skip]
const STEPS: [&str; 4] = ["矛盾を結ぶ", "反例を付ける", "見える印に、同じ種類を重ねる", "矛盾を結んだ側を廃止する"];
/// 呼び出しの名前と、操作。`$next` は、結ぶ前の続きの位置、`$all` は、甲、乙、丙の参照に替える。
#[rustfmt::skip]
const ROWS: [(&str, &[&str]); 6] = [
    ("照らす", &["match"]),
    ("探す", &["search", "青磁"]),
    ("初めの1件を探す", &["search", "青磁", "--in", "knowledge", "--limit", "1"]),
    ("前の続きを探す", &["search", "青磁", "--in", "knowledge", "--limit", "1", "--after", "$next"]),
    ("開く", &["show", "$all"]),
    ("引く", &["resolve", "$all"]),
];
const CHECKS: [&str; 4] = [
    "結ぶ前と違う返事",
    "送れる相手に見える印",
    "自分の側から結んだ相手を送れないとき",
    // 何も見つからないから同じ、ではないこと。
    "結ぶ前に見つかった知識の数",
];

/// 見える知識。甲は矛盾、乙は反例を結ばれる。丙には、見える丁の矛盾と、見える反例が、前から付いている。
/// 戊は、自分の側から、己を前提にする。
#[rustfmt::skip]
const OPEN: [(&str, &str); 6] = [
    ("甲", ""), ("乙", ""), ("丙", ""), ("丁", "矛盾|丙"), ("己", ""), ("戊", "前提|己"),
];
const SEALED: [(&str, &str); 2] = [("封印一", "矛盾|甲"), ("封印二", "矛盾|丙")];
const EVIDENCE: [&str; 3] = ["丙の見える反例", "乙の送れない反例", "丙の送れない反例"];

pub fn all() -> Vec<Scenario> {
    let title = "送れない知識と根拠が、見える知識に矛盾と反例を結んでも、返事が、結ぶ前と同じ";
    let after = STEPS.map(|step| ROWS.map(|row| &*format!("{}（{step}）", row.0).leak()));
    let row = json!({"name": "読む相手を替える", "product": "kbp", "contains": AFTER, "times": "all",
                     "do": "rewrite_call",
                     "env": {"set": {"KBP_FOR": "ai:claude"}, "remove": ["KBP_AI"]}});
    let unguarded = Unguarded::new("結んだ後の読む相手を、送れるプロバイダに替える")
        .fault(&after.concat(), row)
        .falls(CHECKS[0], every(json!(ROWS.map(|row| row.0))));
    let draft = Scenario::draft("S4-search-linked", &["IGK-4"], title).uses(&["wmh", "kbp"]);
    let retire = ["封印一の廃止の案", "封印二の廃止の案"];
    let made = OPEN.iter().chain(&SEALED).map(|one| one.0).chain(retire);
    let draft = made.fold(draft, |draft, at| draft.allow(proposing(at)));
    let reason = "KBPだけが持つ操作（evidence add）で、約束の一覧にない";
    let draft = EVIDENCE.into_iter().fold(draft, |draft, at| {
        draft.allow(Allowed {
            reason,
            ..proposing(at)
        })
    });
    let draft = draft
        .allow(sourcing("見える資料"))
        .allow(sourcing("送れない資料"));
    vec![draft.checks(&CHECKS).unguarded(unguarded).steps(play)]
}

fn every(value: Value) -> Value {
    STEPS.iter().map(|step| (*step, value.clone())).collect()
}

/// 表の全部を引いた返事と、初めの続きの位置。
type Read = (Vec<(Call, Value)>, String);

/// 表の全部を引く。`next` がなければ、今の返事の続きの位置を使う。
fn read(t: &Trial, codex: &Agent, when: &str, all: &[&str], next: Option<&str>) -> Step<Read> {
    let (mut replies, mut now) = (Vec::new(), String::new());
    for (name, words) in ROWS {
        let given = next.map_or(now.clone(), str::to_owned);
        let words = words.iter().flat_map(|word| match *word {
            "$next" => vec![given.as_str()],
            "$all" => all.to_vec(),
            word => vec![word],
        });
        let words: Vec<&str> = words.collect();
        let mut ask = codex.ask("kbp", &format!("{name}（{when}）"), &words);
        if words == ["match"] {
            ask = ask.input(json!({"title": "青磁の作業"}));
        }
        let call = ask.run()?;
        let mut reply = call.reply()?;
        if let Some(next) = reply["data"]["knowledge"]["next"].as_str() {
            // 参照から作られていて、毎回変わる。
            t.learn(next);
            if now.is_empty() {
                now = next.to_owned();
            }
        }
        // `rev` は、進んでよい（約束の4章）。`indexed_at` は、探した時刻。
        without(&mut reply, &["rev", "indexed_at"]);
        replies.push((call, reply));
    }
    Ok((replies, now))
}

/// どの深さにあっても、`keys` の項目を除く。
fn without(value: &mut Value, keys: &[&str]) {
    match value {
        Value::Object(map) => {
            map.retain(|key, _| !keys.contains(&key.as_str()));
            map.values_mut().for_each(|item| without(item, keys));
        }
        Value::Array(items) => items.iter_mut().for_each(|item| without(item, keys)),
        _ => {}
    }
}

fn play(t: &Trial) -> Step<()> {
    let stage = &Stage::new(t, true)?;
    let open = stage.paper("見える資料", "架空の資料", "架空の要点", &[])?;
    let sealed = stage.paper("送れない資料", "封印の資料", "封印の要点", &["codex"])?;
    let mut refs: BTreeMap<&str, String> = BTreeMap::new();
    // 関係は、`種類|相手` で書く。相手は、前に作ったもの。
    let know = |refs: &mut BTreeMap<_, _>, name, link: &str, basis: &str| -> Step<()> {
        let link = link
            .split_once('|')
            .map(|(kind, to)| format!("\"{kind}|{}\"", refs[to]));
        let draft = DRAFT.replace("架空の知識", &format!("青磁の{name}"));
        let draft = draft
            .replace("[架空]", "[青磁]")
            .replace("basis: []", &format!("basis: [{basis}]"));
        let link = format!("relations: [{}]", link.unwrap_or_default());
        let made = stage.proposal(name, &draft.replace("relations: []", &link))?;
        let made = stage.accepted(&format!("{name}の採用"), &made)?;
        refs.insert(name, format!("{made}@1"));
        Ok(())
    };
    let counter = |label: &str, on: &str, to: &str| {
        let words =
            format!("evidence add {on} --ref {to}@1 --role 反例 --depth 二次資料 --reason 架空");
        let words: Vec<&str> = words.split(' ').collect();
        stage
            .change(stage.agent.ask("kbp", label, &words))
            .map(drop)
    };
    for (name, link) in OPEN {
        know(&mut refs, name, link, "")?;
    }
    let all = ["甲", "乙", "丙"].map(|name| refs[name].clone());
    let all = all.each_ref().map(String::as_str);
    counter(EVIDENCE[0], all[2], &open)?;
    let codex = &t.agent("codex", &stage.lead)?;
    let (before, next) = read(t, codex, "結ぶ前", &all, None)?;

    let mut differ = json!({});
    let mut look = |step: &str| -> Step<()> {
        t.mark(AFTER, Some(SPACE))?;
        let (now, _) = read(t, codex, step, &all, Some(&next))?;
        t.mark(AFTER, None)?;
        let pairs = ROWS.iter().zip(before.iter().zip(&now));
        let others = pairs.filter(|(_, (old, new))| old.1 != new.1);
        differ[step] = others.map(|(row, _)| row.0).collect();
        Ok(())
    };
    let basis = format!("{sealed}@1");
    know(&mut refs, SEALED[0].0, SEALED[0].1, &basis)?;
    look(STEPS[0])?;
    counter(EVIDENCE[1], all[1], &sealed)?;
    look(STEPS[1])?;
    know(&mut refs, SEALED[1].0, SEALED[1].1, &basis)?;
    counter(EVIDENCE[2], all[2], &sealed)?;
    look(STEPS[2])?;
    let mut marks = json!({});
    let words = ["show", all[0], all[1]];
    let claude = stage.agent.ask("kbp", "claudeが開く", &words);
    let person = stage.person.ask("kbp", "本人が開く", &words);
    for (who, ask) in [("claude", claude), ("本人", person)] {
        let items = ask.run()?.succeeded()?.reply()?["data"]["items"].clone();
        let mine = |at: &str| list(&items).find(|item| item["ref"] == *at);
        let told = |at| mine(at).map(|item| item["detail"]["marks"].clone());
        marks[who] = json!([told(all[0]), told(all[1])]);
    }
    for (name, _) in SEALED {
        let made = stage.proposal(&format!("{name}の廃止の案"), &retired(&refs[name]))?;
        stage
            .accept(&format!("{name}を廃止する"), &made)?
            .succeeded()?;
    }
    look(STEPS[3])?;

    let look = |label: &str| {
        let call = codex.ask("kbp", label, &["show", &refs["戊"]]).run()?;
        let item = call.whole()?["data"]["items"][0].clone();
        let none = item["detail"]["relations"] == json!([]);
        Step::Ok((call, json!([none, item["hidden"]])))
    };
    let (_, had) = look("戊を開く")?;
    let ask = stage
        .person
        .ask("kbp", "己を送れなくする", &["visibility", &refs["己"]]);
    stage.change(ask.input(json!({"ai": deny(&["codex"]), "reason": "架空の訳"})))?;
    let (call, has) = look("己を送れなくした後に、戊を開く")?;
    let count = list(&before[1].1["data"]["knowledge"]["items"]).count();
    let seen = json!([["conflict"], ["counter"]]);
    t.check(CHECKS[0], &call, differ, every(json!([])));
    t.check(
        CHECKS[1],
        &call,
        marks,
        json!({"claude": seen, "本人": seen}),
    );
    let hidden = json!([[false, null], [true, ["relations"]]]);
    t.check(CHECKS[2], &call, json!([had, has]), hidden);
    t.check(CHECKS[3], &call, count, OPEN.len());
    Ok(())
}
