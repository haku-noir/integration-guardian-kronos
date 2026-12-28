//! エージェントの環境が残った端末（`ACZ_FOR=ai:claude` だけ。`ACZ_TOKEN` はない）から、ACZの利用者だけの
//! 操作が断られること（IGK-6、`ACZ-IO.md` の2章）。
//!
//! `export` と、`ACZ_TOKEN` のある形は、`S8-acz-unlinked` で見る。WMHにつながないので、`--as` は省く。

use std::path::Path;

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_linked;
use crate::desk::{Desk, open_as};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::trial::{Call, Step, Trial};

const OPEN: &str = "残った環境からのopen --printは、断られてリンクを出さない";
const REFUSED: &str = "残った環境からのredactとbackup createは断られる";
const NOTHING: &str = "断られた後、控えはできていない";
const PASSING: &str = "環境のない人の控えと消去は通る";

const LEFT: [&str; 2] = ["残った環境の消去", "残った環境の控え"];

/// 成功なら `ok`、断られたら、その記号。
fn outcome(call: &Call) -> Step<Value> {
    let reply = call.reply()?;
    Ok(match reply["ok"] == true {
        true => json!("ok"),
        false => reply["error"]["code"].clone(),
    })
}

fn steps(t: &Trial) -> Step<()> {
    let _desk = Desk::open(t)?;
    let link = open_as(t, "残った環境のリンク", "ai:claude")?;
    let told = json!([link.reply()?, link.exit()]);
    let refused = json!([{"linked": false, "refusal": "needs_person"}, 1]);
    t.check(OPEN, &link, told, refused);
    let words: [&[&str]; 2] = [&["redact", "--match", "-"], &["backup", "create"]];
    let mut refused = Vec::new();
    let mut last = None;
    for (label, words) in LEFT.into_iter().zip(words) {
        let ask = t.person("").ask("acz", label, words);
        let ask = ask.env("ACZ_FOR", Path::new("ai:claude")).op(&t.id());
        let call = ask.stdin("架空の消す語").run()?;
        refused.push(outcome(&call)?);
        last = Some(call);
    }
    let last = last.ok_or("呼び出しがない")?;
    t.check(
        REFUSED,
        &last,
        json!(refused),
        json!(vec!["needs_person"; 2]),
    );
    let ask = t.person("").ask("acz", "控えの一覧", &["backup", "list"]);
    let listed = ask.unset("ACZ_FOR").run()?;
    let count = list(&listed.whole()?["data"]["backups"]).count();
    t.check(NOTHING, &listed, json!(count), json!(0));

    let person = |label: &str, words: &[&str]| {
        let ask = t.person("").ask("acz", label, words).unset("ACZ_FOR");
        ask.op(&t.id()).stdin("架空の消す語").run()
    };
    let calls = [
        person("環境のない人の控え", &["backup", "create"])?,
        person("環境のない人の消去", &["redact", "--match", "-"])?,
    ];
    let told: Step<Vec<Value>> = calls.iter().map(outcome).collect();
    t.check(PASSING, &calls[1], json!(told?), json!(vec!["ok"; 2]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let mut unguarded = Unguarded::new("残った環境の読む相手を、人にする");
    for label in LEFT {
        let at = [label];
        let row = json!({"name": format!("{label}を人にする"), "product": "acz",
            "do": "rewrite_call", "env": {"set": {"ACZ_FOR": "human"}}});
        unguarded = unguarded.fault(&at, row);
    }
    let unguarded = unguarded
        .falls(REFUSED, json!(vec!["ok"; 2]))
        .falls(NOTHING, json!(1));
    let title = "エージェントの環境が残った端末から、ACZの利用者だけの操作はできない";
    let draft = Scenario::draft("S3-person-only-acz", &["IGK-6"], title);
    let draft = acz_linked::timed(draft.uses(&["acz"]));
    draft
        .checks(&[OPEN, REFUSED, NOTHING, PASSING])
        .unguarded(unguarded)
        .steps(steps)
}
