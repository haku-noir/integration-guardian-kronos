//! 投入、知識、抜粋、台帳の資料、公開範囲を変えた理由に書いた文字列を、KBPで消して、控えから戻す
//! （`S8-kbp-redact`、IGK-5）。用意と、期待の元は [`crate::kbp_redact`]。
//!
//! 読む相手は、AI（`claude`）、人、索引（`index`）。守りを外すと、KBPの消去を、保存の前に止める。

use serde_json::{Value, json};

use crate::actor::list;
use crate::collections::found;
use crate::kbp_redact::{S, Written, asked, excerpts, writing, written};
use crate::restore::{shows, stopped};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::trial::{Call, Step, Trial};
use crate::wmh::kind;

const WHO: [&str; 3] = ["claude", "人", "index"];
const CHECKS: [&str; 7] = [
    "消す前に文字列が残るファイル",
    "消した所と数",
    "outsideにある場所の種類",
    "消した後の返事に、文字列が出た読み手",
    // 抜粋は、読み手ごと。
    "消した分の抜粋は跡になり、残る一文はそのまま",
    "消した後の検索に当たる数と、残るファイル",
    "控えから戻しても、出ない",
];

/// 全員が、照合、見出し、本文、根拠、案、箱を読む。返すのは、最後の呼び出し、知識甲の抜粋、照合が
/// 知識を2つとも拾うか。
fn read(stage: &Stage, w: &Written, at: &str) -> Step<(Call, Value, Value)> {
    let [known, other] = &w.known;
    let label = |who: &str, what: &str| format!("{at}の{who}の{what}");
    let ask = stage.t.agent("claude", &stage.lead)?;
    let ask = ask.ask("kbp", &label("claude", "照合"), &["match"]);
    let matched = ask.input(json!({"title": "架空の対象"})).run()?;
    let picked = json!([shows(&matched, known)?, shows(&matched, other)?]);
    let (mut seen, mut last) = (Vec::new(), None);
    for who in WHO {
        for (what, on) in [("知識", known), ("資料", &w.source), ("投入", &w.entry)] {
            asked(stage, w, who, &label(who, what), &["show", on])?;
        }
        for (what, on) in [("本文", known), ("資料の本文", &w.source)] {
            asked(
                stage,
                w,
                who,
                &label(who, what),
                &["open", on, "--level", "3"],
            )?;
        }
        let (call, one) = excerpts(stage, w, who, &label(who, "根拠"), known)?;
        seen.push(one);
        last = Some(call);
    }
    for (what, on) in [("案丙", &w.waiting[0]), ("案丁", &w.waiting[1])] {
        asked(
            stage,
            w,
            "人",
            &label("人", what),
            &["proposal", "show", on],
        )?;
    }
    asked(stage, w, "人", &label("人", "箱"), &["inbox"])?;
    stage.person.written("kbp", &format!("{at}の書き出し"))?;
    Ok((last.ok_or("読み手がない")?, json!(seen), picked))
}

/// `from` から後の返事で、`S` が出た読み手。
fn saw(t: &Trial, from: &Call) -> Step<Vec<&'static str>> {
    let said = t.saying(from, S)?;
    let by = |who: &&str| {
        let mark = format!("の{who}の");
        said.iter().any(|label| label.contains(&mark))
    };
    Ok(WHO.into_iter().filter(by).collect())
}

/// 人とAIの検索が `S` で当たる数と、`S` が残るファイル。検索の返事は `S` を繰り返すので、[`saw`] の後に行う。
fn left(stage: &Stage, w: &Written, at: &str) -> Step<Value> {
    let mut hits = Vec::new();
    for who in ["claude", "人"] {
        let label = format!("{at}の{who}の検索");
        let call = asked(stage, w, who, &label, &["search", S])?;
        hits.push(found(&call.reply()?).count());
    }
    Ok(json!([hits, stage.t.holding(S)?]))
}

pub fn scenario() -> Scenario {
    let title = "投入、知識、抜粋、資料、理由に書いた文字列を消し、控えから戻しても出ない";
    let three = |one: Value| json!([one.clone(), one.clone(), one]);
    let kept = three(json!([["合言葉は ［消去］", "残る一文"], []]));
    let original = three(json!([[format!("合言葉は {S}"), "残る一文"], []]));
    let data = |name: &str| format!("data/cosmos/main/{name}.sqlite3");
    let wmh = data("underworld/wmh");
    let before = json!([
        data("ocean/backups/kbp-*"),
        data("ocean/index"),
        data("ocean/kbp"),
        wmh
    ]);
    let held = json!([wmh]);
    let unguarded = stopped("消さない", "消す", "kbp", "redact")
        .falls(CHECKS[1], json!([]))
        .falls(CHECKS[2], json!([]))
        .falls(CHECKS[3], json!(WHO))
        .falls(CHECKS[4], json!([original, [true, true]]))
        .falls(CHECKS[5], json!([[2, 3], before]))
        .falls(CHECKS[6], json!([WHO, original, [[2, 3], before]]));

    let draft = Scenario::draft("S8-kbp-redact", &["IGK-5"], title).uses(&["wmh", "kbp"]);
    let draft = writing(draft).checks(&CHECKS).unguarded(unguarded);
    draft.steps(move |t| {
        let stage = Stage::new(t, true)?;
        let w = written(&stage)?;
        let backup = stage.backup("kbp")?;
        let files = t.holding(S)?;
        let ask = ["redact", "--match", "-", "--reason", "架空の訳"];
        let ask = stage.person.ask("kbp", "消す", &ask);
        let redacted = ask.op(&t.id()).stdin(S).run()?;
        t.check(CHECKS[0], &redacted, files, before.clone());
        let reply = redacted.reply().map_or(Value::Null, |r| r["data"].clone());
        let what = |one: &Value| {
            let entry = one["ref"].as_str().unwrap_or_default();
            json!([kind(entry), one["field"], one["count"]])
        };
        let mut places: Vec<Value> = list(&reply["found"]).map(what).collect();
        places.sort_by_key(Value::to_string);
        // 理由の所は、変えた資料の、公開の参照で示す。甲の案と丙の案の抜粋は同じ文章なので、1件
        // （`docs/detail.md` の「消去」の、二度数えない）。
        let expected = json!([
            ["entry", "body", 1],
            ["knowledge", "body", 1],
            ["knowledge", "excerpt", 1],
            ["proposal", "body", 1],
            ["proposal", "excerpt", 1],
            ["source", "reason", 1],
            ["source", "summary", 1],
        ]);
        t.check(CHECKS[1], &redacted, places, expected);
        let place = |one: &Value| {
            let at = one["place"].as_str().and_then(|at| at.split('/').next());
            json!([one["kind"], at])
        };
        let mut outside: Vec<Value> = list(&reply["outside"]).map(place).collect();
        outside.sort_by_key(Value::to_string);
        outside.dedup();
        let expected = json!([["original", "wmh:doc"], ["source", "acz:thread"]]);
        t.check(CHECKS[2], &redacted, outside, expected);

        let (call, seen, picked) = read(&stage, &w, "消した後")?;
        t.check(CHECKS[3], &call, saw(t, &redacted)?, json!([]));
        let expected = json!([kept, [true, true]]);
        t.check(CHECKS[4], &call, json!([seen, picked]), expected);
        let gone = json!([[0, 0], held]);
        t.check(
            CHECKS[5],
            &call,
            left(&stage, &w, "消した後")?,
            gone.clone(),
        );

        let restored = stage.restore("kbp", &backup)?;
        let (call, seen, _) = read(&stage, &w, "戻した後")?;
        let by = saw(t, &restored)?;
        let rest = left(&stage, &w, "戻した後")?;
        let nobody = json!([[], kept, gone]);
        t.check(CHECKS[6], &call, json!([by, seen, rest]), nobody);
        Ok(())
    })
}
