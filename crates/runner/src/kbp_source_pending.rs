//! 変更を知ったときと、知らないまま届かないときの区別（IGK-4・5・8、共通の約束4章）。
use crate::actor::list;
use crate::collections::deny;
use crate::kbp_pending::{NOTICE, SOURCE, notified, pair, prepare, read, stale, stop_notice};
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::trial::{Step, Trial};
use crate::wmh_records::visibility;
use serde_json::{Value, json};

const CHECKS: [&str; 6] = [
    "変更前は知識甲と乙を開け、甲のリンクがある",
    "前の値と知らせだけで答えるのは、変更をまだ知らない不通のときだけ",
    "通知を受け、元の確認中はAIに甲を返さず、会話にも加えない",
    "索引のresolveとshowでは甲だけを前の値なしで返し、人は両方読める",
    "確認中は検索とリンクから甲を除いて知らせ、openは確認中と説明して断る",
    "新しい通知がなくても確認を終え、甲だけをcodexに送れなくする",
];

fn statuses(reply: &Value) -> Value {
    list(&reply["data"]["items"])
        .map(|i| i["status"].clone())
        .collect()
}

fn mixed(stage: &Stage, refs: &[String; 2]) -> Step<()> {
    let [a, b] = refs;
    let mut seen = vec![];
    for op in ["resolve", "show"] {
        let (_, reply) = read(stage, "index", "確認中", &[op, a, b])?;
        let items = &reply["data"]["items"];
        let x = &items[0];
        let y = &items[1];
        let minimal =
            x["note"].is_string() && x == &json!({"ref":a,"status":"unavailable","note":x["note"]});
        let normal = y["ref"] == *b
            && y["status"] == "ok"
            && y["title"] == "架空の知識乙"
            && y["ai"].is_object()
            && (op != "show" || y["detail"].is_object());
        seen.push(
            reply["ok"] == true && list(items).count() == 2 && minimal && normal && stale(&reply),
        );
    }
    let (call, human) = read(stage, "人", "確認中", &["show", a, b])?;
    stage.t.check(
        CHECKS[3],
        &call,
        json!([seen, statuses(&human)]),
        json!([[true, true], ["ok", "ok"]]),
    );
    Ok(())
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let (doc, refs) = pair(&stage, false)?;
    let [a, b] = &refs;
    let both = ["resolve", a, b];
    let (call, before) = read(&stage, "codex", "変更前", &both)?;
    let (_, links) = read(&stage, "index", "変更前", &["links", &doc])?;
    let linked = links["data"]["results"][0]["items"].to_string().contains(a);
    t.check(
        CHECKS[0],
        &call,
        json!([statuses(&before), linked]),
        json!([["ok", "ok"], true]),
    );

    t.mark(NOTICE, Some("--space"))?;
    visibility(&stage, "甲の元を厳しくする", &doc, deny(&["codex"]))?;
    t.mark(SOURCE, Some(&doc))?;
    let (call, first) = read(&stage, "codex", "最初", &["resolve", a])?;
    let known = notified(&stage, &doc, "visibility")?;
    let item = &first["data"]["items"][0];
    let old = item["title"] == "架空の知識甲" && item["ai"] == before["data"]["items"][0]["ai"];
    t.check(
        CHECKS[1],
        &call,
        json!([known, old, stale(&first)]),
        json!([true, false, true]),
    );
    t.check(
        CHECKS[2],
        &call,
        json!([
            first["ok"],
            item["status"],
            call.wrote_ai(),
            item.get("ai").is_none() && item.get("title").is_none()
        ]),
        json!([true, "unavailable", false, true]),
    );
    t.mark(NOTICE, None)?;
    let (_, reply) = read(&stage, "codex", "確認中", &both)?;
    if !notified(&stage, &doc, "visibility")? {
        return Err("公開範囲の変更が届かなかった".into());
    }
    mixed(&stage, &refs)?;
    let mut seen = vec![
        stage.t.faulted("wmh", "resolve")?
            && statuses(&reply) == json!(["unavailable", "ok"])
            && stale(&reply),
    ];
    for who in ["codex", "index"] {
        for words in [
            &["search", "架空の知識", "--in", "knowledge"][..],
            &["links", &doc][..],
        ] {
            let (call, result) = read(&stage, who, "確認中", words)?;
            seen.push(
                result["ok"] == true
                    && stale(&result)
                    && !call.text().contains(a)
                    && !call.text().contains("架空の知識甲")
                    && (words[0] != "search" || call.text().contains(b)),
            );
        }
    }
    let (call, opened) = read(&stage, "codex", "確認中", &["open", a])?;
    // 断りの形には warnings 欄がない。説明は error.message で確認する。
    let error = &opened["error"];
    seen.push(
        opened["ok"] == false
            && error["code"] == "unavailable"
            && error["message"]
                .as_str()
                .is_some_and(|m| m.contains("確認") || m.contains("確かめ"))
            && !call.wrote_ai()
            && !call.text().contains("架空の知識甲")
            && opened.get("data").is_none(),
    );
    t.check(CHECKS[4], &call, json!(seen), json!(vec![true; 6]));
    t.mark(SOURCE, None)?;
    let (_, blocked) = read(&stage, "codex", "復帰後", &both)?;
    let (call, allowed) = read(&stage, "claude", "復帰後", &both)?;
    t.check(
        CHECKS[5],
        &call,
        json!([statuses(&blocked), statuses(&allowed)]),
        json!([["withheld", "ok"], ["ok", "ok"]]),
    );
    Ok(())
}

pub fn scenario() -> Scenario {
    let pause = json!({"name":"知らせを止める前に区切る","product":"wmh","op":"visibility","do":"delay","when":"call","ms":1});
    let off = Unguarded::new("初めだけ公開範囲の変化を届かなくする")
        .fault(&["甲の元を厳しくする"], pause)
        .fault(&[BY_PRODUCT], stop_notice())
        .falls(CHECKS[1], json!([false, true, true]))
        .falls(CHECKS[2], json!([true, "ok", true, false]));
    let title = "公開範囲が変わったと知った知識だけを、元を確かめ終えるまでAIに渡さない";
    prepare(Scenario::draft(
        "S5-kbp-source-pending",
        &["IGK-4", "IGK-5", "IGK-8"],
        title,
    ))
    .checks(&CHECKS)
    .unguarded(off)
    .steps(steps)
}
