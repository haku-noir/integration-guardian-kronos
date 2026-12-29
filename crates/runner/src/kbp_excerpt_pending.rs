//! 同じ版の二つの抜粋は、原本を読めるまで両方伏せ、読めたら片方だけを消す（約束5章）。
use crate::actor::list;
use crate::kbp_pending::{A, B, NOTICE, SOURCE, notified, pair, prepare, read, stop_notice};
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::redact::erase;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::trial::{Call, Step, Trial};
use serde_json::{Value, json};

const CHECKS: [&str; 5] = [
    "同じ版から写した別々の二つの文を開ける",
    "消去を知った直後は、AIと索引には両方を伏せて原本の確認中と知らせ、人には見せる",
    "知らせを受け、不通が続いても、消さずに伏せる",
    "原本を再確認すると、甲だけが消え、乙は全員に戻る",
    "元の製品が消去を知らせ、KBPが原本を開き直そうとした",
];

/// 確認中、確認済みの消去、原文を区別。返事の別の場所への漏れも見る。
fn look(stage: &Stage, refs: &[String; 2], at: &str) -> Step<(Call, Value)> {
    let mut seen = vec![];
    let mut last = None;
    for who in ["claude", "index", "人"] {
        for (on, text) in refs.iter().zip([A, B]) {
            let (call, r) = read(
                stage,
                who,
                &format!("{at}の{text}"),
                &["open", on, "--level", "4"],
            )?;
            let items = list(&r["data"]["parts"]).flat_map(|p| list(&p["items"]));
            let entries: Vec<_> = items.collect();
            let checking = list(&r["warnings"]).any(|w| {
                let m = w["message"].as_str().unwrap_or_default();
                w["code"] == "stale_source"
                    && m.contains("原本")
                    && (m.contains("確かめ") || m.contains("確認"))
            });
            let state = match entries.as_slice() {
                [item] if item["excerpt"] == text && (who == "人" || !checking) => "原文",
                [item]
                    if item.get("excerpt") == Some(&Value::Null)
                        && item["hidden"] == json!(["excerpt"])
                        && checking
                        && !call.text().contains(text) =>
                {
                    "確認中"
                }
                [item]
                    if item["excerpt"] == "［消去］"
                        && !checking
                        && !call.text().contains(text) =>
                {
                    "消去"
                }
                _ => "不一致",
            };
            seen.push(state);
            last = Some(call);
        }
    }
    Ok((last.ok_or("読む相手がない")?, json!(seen)))
}

fn visible() -> Value {
    json!(vec!["原文"; 6])
}
fn pending() -> Value {
    json!(["確認中", "確認中", "確認中", "確認中", "原文", "原文"])
}
fn after(pair: [&str; 2]) -> Value {
    json!([pair; 3].concat())
}

/// 古い位置を断られ、今の位置を控え、その世代の先頭から対象の消去を読んだか。
fn replay(t: &Trial, doc: &str) -> Step<bool> {
    let mut reset = false;
    let mut start = None;
    for (args, r) in t.notices("wmh")? {
        if r["error"]["code"] == "resync" {
            reset = true;
            start = None;
            continue;
        }
        if !reset || r["ok"] != true {
            continue;
        }
        let mut words = list(&args).filter_map(Value::as_str);
        let after = words.find(|w| *w == "--after").and_then(|_| words.next());
        if after.is_none() {
            start = r["data"]["position"]
                .as_str()
                .and_then(|p| p.split_once(':'))
                .map(|(generation, _)| format!("{generation}:0"));
        } else if after == start.as_deref()
            && list(&r["data"]["items"])
                .any(|i| i["type"] == "redacted" && i["ref"] == format!("{doc}@1"))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn steps(t: &Trial, restore: bool) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let (doc, refs) = pair(&stage, true)?;
    let (call, before) = look(&stage, &refs, "消す前")?;
    t.check(CHECKS[0], &call, before, visible());
    let backup = restore.then(|| stage.backup("wmh")).transpose()?;
    // 守りを外すと甲の消去は中継役が止める。その場合だけ代わりに乙を消す。
    let erased = erase(&stage, "甲を消す", &[], A)?.unrefused()?;
    if erased.reply().is_err() {
        erase(&stage, "乙を消す", &[], B)?.succeeded()?;
    }
    if let Some(id) = backup {
        stage.restore("wmh", &id)?.succeeded()?;
    }
    t.mark(SOURCE, Some(&doc))?;
    t.mark(NOTICE, Some("--space"))?;
    let (call, first) = look(&stage, &refs, "通知直後")?;
    t.check(CHECKS[1], &call, first, pending());
    t.mark(NOTICE, None)?;
    let (call, next) = look(&stage, &refs, "不通の続き")?;
    t.check(CHECKS[2], &call, next, pending());
    let delivered = notified(&stage, &doc, "redacted")?;
    let refused = t.faulted("wmh", "show")?;
    t.check(
        CHECKS[4],
        &call,
        json!([delivered, refused, !restore || replay(t, &doc)?]),
        json!([true, true, true]),
    );
    t.mark(SOURCE, None)?;
    let (call, final_state) = look(&stage, &refs, "復帰後")?;
    t.check(CHECKS[3], &call, final_state, after(["消去", "原文"]));
    Ok(())
}

pub fn scenario(restore: bool) -> Scenario {
    let (id, title) = if restore {
        (
            "S8-kbp-excerpt-pending",
            "WMHを戻した後の消去を読み直し、原本を開けるまで抜粋を伏せ、消した文だけを消す",
        )
    } else {
        (
            "S5-kbp-excerpt-pending",
            "消去を知ったら、同じ版の抜粋を原本の確認まで伏せ、消した文だけを消す",
        )
    };
    let stop = json!({"name":"甲を残す","product":"wmh","op":"redact","do":"stop_before"});
    let off = Unguarded::new("甲の代わりに乙を消し、初めの読み取りの間だけ消去の知らせも止める")
        .fault(&["甲を消す"], stop)
        .fault(&[BY_PRODUCT], stop_notice())
        .falls(CHECKS[1], visible())
        .falls(CHECKS[3], after(["原文", "消去"]));
    prepare(Scenario::draft(id, &["IGK-4", "IGK-5", "IGK-8"], title))
        .checks(&CHECKS)
        .unguarded(off)
        .steps(move |t| steps(t, restore))
}
