//! 通知は通し、元を開き直す呼び出しだけを止める（共通の約束4・5章）。
use crate::actor::list;
use crate::kbp_redact::read_as;
use crate::plan::BY_PRODUCT;
use crate::scenario::Draft;
use crate::scenarios::Stage;
use crate::sends::{first, proposing};
use crate::trial::{Call, Step};
use crate::wmh_erased_away::cite;
use serde_json::{Value, json};

pub const SOURCE: &str = "<開けない文書>";
pub const NOTICE: &str = "<届かない変化>";
pub const A: &str = "架空ノ瑠璃ノ水車";
pub const B: &str = "架空ノ琥珀ノ帆柱";

pub fn blocked(name: &str, mark: &str) -> Value {
    json!({"name":name,"product":"wmh","contains":mark,"times":"all","do":"stop_before"})
}

pub fn prepare(draft: Draft) -> Draft {
    draft
        .uses(&["wmh", "kbp"])
        .allow(proposing("甲の案"))
        .allow(proposing("乙の案"))
        .fault(&[BY_PRODUCT], blocked("原本を開けなくする", SOURCE))
}

/// 同じ版の別々の文を写す。公開範囲の試験だけ乙の原本を分ける。
pub fn pair(stage: &Stage, same: bool) -> Step<(String, [String; 2])> {
    let doc = |label: &str, body: &str| -> Step<String> {
        let ask = stage.person.ask("wmh", label, &["doc", "add"]);
        let input = json!({"title":label,"body":body,"state":"current"});
        first(&stage.change(ask.input(input))?, "doc")
    };
    let both = format!("{A}\n{B}");
    let a = doc("架空の原本甲", if same { &both } else { A })?;
    let b = if same {
        a.clone()
    } else {
        doc("架空の原本乙", B)?
    };
    let refs = [cite(stage, "甲", &a, A)?, cite(stage, "乙", &b, B)?];
    Ok((a, refs))
}

pub fn read(stage: &Stage, who: &str, at: &str, args: &[&str]) -> Step<(Call, Value)> {
    let label = format!("{at}の{who}の{}", args[0]);
    let call = read_as(stage, &stage.automation, who, &label, args)?;
    let reply = call.reply()?;
    stage.t.learn_stale(&reply);
    Ok((call, reply))
}

pub fn stale(reply: &Value) -> bool {
    list(&reply["warnings"]).any(|w| w["code"] == "stale_source")
}

/// 守りを外すと、最初の観測が済むまで通知も届かない。
pub fn stop_notice() -> Value {
    let mut row = blocked("変化を届かなくする", NOTICE);
    row["op"] = json!("changes");
    row
}

pub fn notified(stage: &Stage, doc: &str, kind: &str) -> Step<bool> {
    Ok(stage.t.notices("wmh")?.iter().any(|(_, reply)| {
        list(&reply["data"]["items"]).any(|one| {
            one["type"] == kind
                && one["ref"]
                    .as_str()
                    .is_some_and(|s| s.split('@').next() == Some(doc))
        })
    }))
}
