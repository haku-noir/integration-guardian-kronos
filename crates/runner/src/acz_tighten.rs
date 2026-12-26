//! 依頼が渡った後で、元の会話を送れなくするシナリオ（S5）。
//!
//! 期待の値は、約束の4章「後から `deny` に変わったとき」、`ACZ-IO.md` の「`changes` の種類」、ACZの
//! `docs/DETAIL.md` の9章「後からたどれるようにする」から書く。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::{arrived, deny, read, value, values};
use crate::desk::{Desk, Talk, fine};
use crate::letters::{acz, launch, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::trial::{Call, Step, Trial};

pub(crate) fn all() -> Vec<Scenario> {
    vec![tighten()]
}

const CHECKS: [&str; 6] = [
    "厳しくする前の値",
    "厳しくした後のresolve",
    "厳しくした後のthread read",
    "厳しくした後のchanges",
    "緩めた後の値",
    "緩めた後に足されたchanges",
];

fn earlier(name: &str) -> String {
    format!("架空の前の話{name}")
}

/// 何も送れなくなっていない、BとCの値。
fn clear(name: &str) -> Value {
    json!([
        ["ok", "ok", "ok", "ok"],
        [earlier(name), ["ok", "ok", "ok"]]
    ])
}

/// A、B、Cの会話の値を、`codex` から読む。返すのは、会話ごとの `[resolve の状態, thread read]`。
fn seen(t: &Trial, label: &str, talks: &[(&str, &Talk, usize)]) -> Step<(Call, Vec<Value>)> {
    let mut last = None;
    let mut found = Vec::new();
    for (name, talk, turns) in talks {
        let (call, one) = values(t, &format!("{label}の{name}"), talk, *turns)?;
        last = Some(call);
        found.push(one);
    }
    Ok((last.ok_or("会話がない")?, found))
}

/// `position` より後の知らせ。`[会話の名前, 種類, 初めのTurn, 操作した人, 値を決めた操作か]` を、
/// 名前の順に。同じ行は、1つにする。
pub(crate) fn moved(
    t: &Trial,
    label: &str,
    position: &str,
    talks: &[(&str, &Talk, usize)],
    op: &str,
) -> Step<(Call, Vec<Value>)> {
    let call = read(t, "index", label, &["changes", "--after", position])?;
    let reply = call.reply()?;
    let mut found: Vec<Value> = list(&reply["data"]["items"])
        .map(|item| {
            let named = talks
                .iter()
                .find(|(_, talk, _)| item["ref"] == format!("acz:thread/{}", talk.id()));
            let name = named.map_or("ほかの会話", |(name, ..)| name);
            json!([
                name,
                item["type"],
                item["first_turn"],
                item["actor"],
                item["op"] == op
            ])
        })
        .collect();
    found.sort_by_key(Value::to_string);
    found.dedup();
    Ok((call, found))
}

fn tighten() -> Scenario {
    let title =
        "依頼で渡した後に元の会話を送れなくすると、渡した先のTurnも送れなくなり、緩めても戻らない";
    // 1番は利用者の文だけ。2番で依頼を受ける。3番は、催促か返信なしの知らせ。
    let open = |turns: usize| {
        let each = vec![json!("ok"); turns];
        json!([vec![json!("ok"); turns + 1], ["架空の頼み", each]])
    };
    let kept = json!([
        ["withheld", "ok", "withheld", "withheld"],
        [null, ["ok", "withheld", "withheld"]]
    ]);
    let changed = |name: &str, turn: u64| json!([name, "visibility", turn, null, true]);
    let unguarded = Unguarded::new("厳しくしない")
        .fault(
            &["Aを送れなくする"],
            json!({"name": "厳しくしない", "product": "desk", "do": "loosen"}),
        )
        .falls(
            CHECKS[1],
            json!([["ok", "ok"], clear("B")[0], clear("C")[0]]),
        )
        .falls(CHECKS[2], json!([open(1)[1], clear("B")[1], clear("C")[1]]))
        .falls(CHECKS[3], json!([]))
        .falls(CHECKS[4], json!([open(1), clear("B"), clear("C")]))
        .falls(CHECKS[5], json!([]));
    Scenario::draft("S5-acz-tighten", &["IGK-5"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(move |t| {
            let desk = Desk::open(t)?;
            desk.overlapping();
            let send = |to: &str, body: &str| {
                let op = t.id();
                acz(&[
                    "send", "--to", to, "--kind", "request", "--body", body, "--op", &op,
                ])
            };
            // 開いた順に、B、C、A。
            let script = [
                launch(1, &[turn(&[]), turn(&[send("<c", "架空の依頼B")])]),
                launch(2, &[]),
                launch(3, &[turn(&[send("<b", "架空の依頼A")])]),
            ];
            let b = desk.talk("会話", "claude", &script.concat())?;
            let c = desk.beside("Cの会話を作る", &b, "claude", None)?;
            let a = desk.beside("Aの会話を作る", &b, "claude", None)?;
            t.plant("work/会話/b", b.id())?;
            t.plant("work/会話/c", c.id())?;
            for (label, talk, text) in [
                ("Bの前の話", &b, earlier("B")),
                ("Cの前の話", &c, earlier("C")),
                ("Aに頼む", &a, "架空の頼み".to_owned()),
            ] {
                fine(&desk.send(label, talk, &t.id(), &text)?)?;
                if talk.id() != a.id() {
                    desk.ended(&format!("{label}：応答が終わる"), talk)?;
                }
            }
            arrived(&desk, "Bに返信なしが届く", &b, ("silent", 1), true)?;
            desk.ended("Bの応答が終わる", &b)?;
            desk.ended("Cの応答が終わる", &c)?;
            desk.ended("Aの応答が終わる", &a)?;

            let talks = [("A", &a, 1), ("B", &b, 3), ("C", &c, 3)];
            let (call, before) = seen(t, "前", &talks)?;
            let expected = json!([open(1), clear("B"), clear("C")]);
            t.check(CHECKS[0], &call, json!(before), expected);
            let start = read(t, "index", "位置を取る", &["changes"])?.reply()?;
            let position = start["data"]["position"].as_str();
            let position = position.ok_or_else(|| format!("位置がない: {start}"))?;

            let op = value(t, &desk, "Aを送れなくする", &a, deny())?;
            let (call, after) = seen(t, "後", &talks)?;
            let part = |at: usize| after.iter().map(|one| one[at].clone()).collect::<Vec<_>>();
            let expected = json!([["withheld", "withheld"], kept[0], kept[0]]);
            t.check(CHECKS[1], &call, json!(part(0)), expected);
            let expected = json!(["withheld", kept[1], kept[1]]);
            t.check(CHECKS[2], &call, json!(part(1)), expected);
            let (call, first) = moved(t, "厳しくした知らせ", position, &talks, &op)?;
            let expected = json!([changed("A", 1), changed("B", 2), changed("C", 2)]);
            t.check(CHECKS[3], &call, json!(first), expected);

            let eased = value(t, &desk, "Aを緩める", &a, json!({"all": "allow"}))?;
            let (call, after) = seen(t, "緩めた後", &talks)?;
            t.check(CHECKS[4], &call, json!(after), json!([open(1), kept, kept]));
            // 値を決めた操作が違うので、初めの知らせは、`false` になる。
            let (call, all) = moved(t, "緩めた知らせ", position, &talks, &eased)?;
            let added: Vec<&Value> = all.iter().filter(|row| row[4] == true).collect();
            t.check(CHECKS[5], &call, json!(added), json!([changed("A", 1)]));
            Ok(())
        })
}
