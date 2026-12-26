//! `open` を、送れるもの、送れないもの、会話の値より厳しいもの、古い版で開く（S4、IGK-4、IGK-9）。
//!
//! 守りを外すと、読む相手が送れるプロバイダに替わり、会話の値のファイルが外れ、古い版の印が消える。

use serde_json::{Value, json};

use crate::actor::{Agent, list};
use crate::collections::collecting;
use crate::index_kbp::SOURCES;
use crate::open_setup::{ROWS, cited, prepare, written};
use crate::plan::{Allowed, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{proposing, sourcing};
use crate::staging::World;
use crate::trial::{Call, Step};

const ANSWERS: &str = "対象ごとの答え（resolve、show、段1〜5）";
const REFUSALS: &str = "送れないものの断り方の種類";
const EVIDENCE: &str = "段4の根拠と cited_by";
const COUNTED: &str = "cited_by の省いた件数";
const RESTRICTED: &str = "分けたものと、会話の値への書き足し";
const OLD: &str = "古い版の見え方";

/// 対象と、`resolve`・`show`・段1〜5の答え（全部同じなら1つ）。守りがあるときと、外したとき。
#[rustfmt::skip]
const TARGETS: &[(&str, &str, &str, &str)] = &[
    ("K開", "$K開$@1", "ok", "ok"),
    ("K封", "$K封$@1", "withheld", "ok"),
    ("資料開", "$資料開$@1", "ok", "ok"),
    ("資料封", "$資料封$@1", "withheld", "ok"),
    ("Git開の前の版", "$Git開$", "ok", "ok"),
    ("Git封の前の版", "$Git封$", "withheld", "ok"),
    ("Git開", "$Git開新$", "ok", "ok"),
    ("Git封", "$Git封新$", "withheld", "ok"),
    ("Git封にない文書", "$Git封なし$", "withheld", "not_found"),
    ("Git封にないコミット", "$Git封無版$", "withheld", "not_found"),
    ("Git開にない文書", "$Git開なし$", "not_found", "not_found"),
    ("ない知識", "$ない知識$", "not_found", "not_found"),
    ("ない資料", "$ない資料$", "not_found", "not_found"),
];

fn label(text: String) -> &'static str {
    text.leak()
}

fn answered(name: &str) -> Vec<&'static str> {
    let ops = ["resolve", "show", "段1", "段2", "段3", "段4", "段5"];
    ops.map(|op| label(format!("{name} {op}"))).into()
}

fn open<'t>(agent: &Agent<'t>, label: &str, on: &str, level: &str) -> Step<Call> {
    agent
        .ask("kbp", label, &["open", on, "--level", level])
        .run()
}

pub fn all() -> Vec<Scenario> {
    let title =
        "open は、送れないものを出さず、分けたものを開くと会話の値に書き足し、古い版はそう示す";
    let answers: Vec<&str> = TARGETS.iter().flat_map(|row| answered(row.0)).collect();
    let evidence = ["K開の根拠", "資料開を挙げた知識", "Git開を挙げた知識"];
    let talk = ["分ける", "資料封を開く", "Git封を開く", "K封を開く"];
    let old = ["前の版の文書", "前の版の知識"];
    let rewrite = |name: &str, mark: &str, change: Value| {
        let mut row = json!({"name": name, "product": "kbp", "contains": mark, "times": "all"});
        for (key, value) in change.as_object().into_iter().flatten() {
            row[key] = value.clone();
        }
        row
    };
    let reader = json!({"do": "rewrite_call", "env": {"set": {"KBP_FOR": "ai:claude"}}});
    let no_file = json!({"do": "rewrite_call", "env": {"remove": ["KBP_AI", "WMH_AI"]}});
    let no_sign = json!({"do": "rewrite_reply", "set": {"$.data.heading.changed": false,
        "$.data.heading.current": null}});
    let same = json!({"do": "rewrite_reply", "set": {"$.data.heading.current_version": 1}});
    let lost: Value = TARGETS.iter().map(|row| (row.0, json!(row.3))).collect();
    let unguarded = Unguarded::new("読む相手を替え、会話の値のファイルと、古い版の印を外す")
        .fault(
            &[&answers[..], &evidence].concat(),
            rewrite("読み手を替える", "<読む>", reader),
        )
        .fault(&talk, rewrite("値のファイルを外す", "<会話>", no_file))
        .fault(
            &old[..1],
            rewrite("前の版の印を消す", "<前の文書>", no_sign),
        )
        .fault(&old[1..], rewrite("版の番号を揃える", "<前の知識>", same))
        .falls(ANSWERS, lost)
        .falls(REFUSALS, 0)
        .falls(
            EVIDENCE,
            json!([
                "Git開 資料開／分けた Git封 資料封",
                "K開／分けた K封",
                "K開／分けた K封"
            ]),
        )
        .falls(COUNTED, 0)
        .falls(
            RESTRICTED,
            json!({"分けた": "", "分けた時": "", "開いた後": ""}),
        )
        .falls(OLD, json!(["false なし", "1 1"]));
    let mut draft =
        Scenario::draft("S4-open-kbp", &["IGK-4", "IGK-9"], title).uses(&["wmh", "kbp"]);
    draft = collecting(draft, &["取り込み元を登録", "読み直す", "もう一度読み直す"]);
    for (n, row) in SOURCES.iter().chain(ROWS).enumerate() {
        let at = label(format!("用意{}", n + 1));
        if row.0 == "source add" {
            draft = draft.allow(sourcing(at));
        } else if row.0 == "proposal add" {
            draft = draft.allow(proposing(at));
        } else if row.0.starts_with("evidence add ") {
            let reason = "KBPだけが持つ操作（evidence add）で、約束の一覧にない";
            draft = draft.allow(Allowed {
                reason,
                ..proposing(at)
            });
        }
    }
    let draft = draft
        .allow(proposing("元の版"))
        .allow(proposing("直した版"));
    let checks = [ANSWERS, REFUSALS, EVIDENCE, COUNTED, RESTRICTED, OLD];
    vec![draft.checks(&checks).unguarded(unguarded).steps(move |t| {
        let stage = Stage::new(t, true)?;
        let mut world = World::new(&stage, "kbp", "資料封");
        prepare(&mut world)?;
        let codex = t.agent("codex", &stage.lead)?;
        t.mark("<読む>", Some("--space"))?;
        let (mut told, mut refusals, mut last) = (json!({}), Vec::new(), None);
        for &(name, on, ..) in TARGETS {
            let on = world.fill(on)?;
            let mut row = Vec::new();
            for (n, label) in answered(name).into_iter().enumerate() {
                let call = match n {
                    0 => codex.ask("kbp", label, &["resolve", &on]).run()?,
                    1 => codex.ask("kbp", label, &["show", &on]).run()?,
                    _ => open(&codex, label, &on, &(n - 1).to_string())?,
                };
                let reply = call.reply()?;
                let error = &reply["error"];
                let answer = match (reply["ok"] == true, n) {
                    (true, 0 | 1) => reply["data"]["items"][0]["status"].clone(),
                    (true, _) => json!("ok"),
                    (false, _) => error["code"].clone(),
                };
                if error["code"] == "withheld" {
                    // Gitの文書は、渡した参照の、パスを除いた形を返す。
                    let asked =
                        list(&error["refs"]).all(|r| r.as_str().is_some_and(|r| on.starts_with(r)));
                    let form = json!([error["message"], error["rule"], error["missing"], asked]);
                    if !refusals.contains(&form) {
                        refusals.push(form);
                    }
                }
                row.push(answer.as_str().unwrap_or("読めない").to_owned());
                last = Some(call);
            }
            row.dedup();
            told[name] = json!(row.join(" "));
        }
        let last = last.ok_or("対象がない")?;
        let kept: Value = TARGETS.iter().map(|row| (row.0, json!(row.2))).collect();
        t.check(ANSWERS, &last, told, kept);
        t.check(REFUSALS, &last, refusals.len(), 1);

        let fresh = t.agent("codex", &stage.lead)?;
        let (mut told, mut counts) = (Vec::new(), Vec::new());
        for (label, on) in evidence.iter().zip(["$K開$@1", "$資料開$@1", "$Git開$"]) {
            let call = open(&fresh, label, &world.fill(on)?, "4")?.succeeded()?;
            told.push(cited(&world, &call.reply()?));
            counts.push(call.reply()?["more"]["withheld"].clone());
        }
        t.check(
            EVIDENCE,
            &last,
            json!(told),
            json!(["Git開 資料開", "K開", "K開"]),
        );
        // 資料開に結ばれた送れないものは、K封だけ。
        t.check(COUNTED, &last, counts[1].clone(), 1);
        t.mark("<読む>", None)?;

        let claude = t.agent("claude", &stage.lead)?;
        t.mark("<会話>", Some("--space"))?;
        let on = world.fill("$K開$@1")?;
        let call = open(&claude, talk[0], &on, "4")?.succeeded()?;
        let split = cited(&world, &call.reply()?);
        let apart = split.split_once("／分けた ").map_or("", |(_, apart)| apart);
        let first = written(&world, &claude, 1)?;
        let before = claude.read()?.len();
        for (label, on) in talk[1..].iter().zip(["$資料封$@1", "$Git封$", "$K封$@1"]) {
            open(&claude, label, &world.fill(on)?, "2")?.succeeded()?;
        }
        let after = written(&world, &claude, before)?;
        let observed = json!({"分けた": apart, "分けた時": first, "開いた後": after});
        let expected = json!({"分けた": "Git封 資料封", "分けた時": "Git開 K開 資料開",
            "開いた後": "Git封:codex K封:codex 資料封:codex"});
        t.check(RESTRICTED, &call, observed, expected);
        t.mark("<会話>", None)?;

        let codex = t.agent("codex", &stage.lead)?;
        t.mark("<前の文書>", Some("--space"))?;
        let on = world.fill("$Git開$")?;
        let file = open(&codex, old[0], &on, "1")?.succeeded()?;
        let heading = file.reply()?["data"]["heading"].clone();
        let current = heading["current"].as_str();
        let current = current.map_or("なし".to_owned(), |on| world.planted.name(on));
        t.mark("<前の文書>", None)?;
        t.mark("<前の知識>", Some("--space"))?;
        let on = world.fill("$K古$@1")?;
        let known = open(&codex, old[1], &on, "1")?.succeeded()?;
        let version = known.reply()?["data"]["heading"].clone();
        let observed = json!([
            format!("{} {current}", heading["changed"]),
            format!("{} {}", version["version"], version["current_version"]),
        ]);
        t.check(OLD, &known, observed, json!(["true Git開新", "1 2"]));
        Ok(())
    })]
}
