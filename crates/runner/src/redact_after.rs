//! 控えの後に作った対象の本文を消してから、その控えに戻す（IGK-1・5、約束の5章「控えから戻したとき」）。
//! 戻した中身に対象はないが、消したことは、続きの変化に残る。控えの前に作る形は、`S8-wmh-redact` と
//! `S8-kbp-redact` で見る。

use serde_json::{Value, json};

use crate::actor::list;
use crate::adoption::DRAFT;
use crate::plan::Unguarded;
use crate::redact::{SECRET, continued, what};
use crate::restore::{numbers, shows};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::proposing;
use crate::trial::{Step, Trial};

const CHECKS: [&str; 5] = [
    "WMHとKBPを、番号を引き継いで戻せる",
    "戻した後、消した対象はない",
    "WMHの続きの変化に、消したことが残る",
    "KBPの続きの変化に、消したことが残る",
    "秘密が、返事にもファイルにも残らない",
];

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let backups = [stage.backup("wmh")?, stage.backup("kbp")?];
    let words = format!("前の文。{SECRET}。後の文。");
    let task = stage.task_for("作業を作る", &words)?;
    let text = DRAFT.replace("架空の場面", &words);
    let made = stage.proposal("知識の案", &text)?;
    let known = stage.accepted("知識を採用する", &made)?;
    let made = [("wmh", task), ("kbp", known)];

    let mut restored = vec![];
    for (product, _) in &made {
        let own = ["redact", "--match", "-", "--reason", "架空の訳"];
        let ask = stage.person.ask(product, &format!("{product}で消す"), &own);
        // 守りを外すと呼ばないので、返事がない。消せたかは、下の確かめで見る。
        ask.op(&t.id()).stdin(SECRET).run()?;
    }
    for ((product, _), backup) in made.iter().zip(&backups) {
        let label = format!("{product}を戻す");
        let input = json!({ "backup": backup });
        restored.push(stage.restore_from(product, &label, input)?);
    }
    let told = json!([numbers(&restored[0]), numbers(&restored[1])]);
    let carried = json!(["ok", "carried"]);
    t.check(CHECKS[0], &restored[1], told, json!([carried, carried]));

    let (mut gone, mut told, mut last) = (vec![], vec![], None);
    for ((product, on), restored) in made.iter().zip(&restored) {
        let on = on.split('@').next().unwrap_or_default();
        let ask = |label: String, words: &[&str]| stage.person.ask(product, &label, words).run();
        let call = ask(format!("{product}の対象を開く"), &["resolve", on])?;
        gone.push(call.reply()?["data"]["items"][0]["status"].clone());
        told.push(shows(&call, SECRET)?);
        let since = continued(restored)?;
        let words = ["changes", "--type", "redacted", "--after", &since];
        let call = ask(format!("{product}の続きの変化"), &words)?;
        told.push(shows(&call, SECRET)?);
        let items = call.whole()?["data"]["items"].clone();
        let mut found: Vec<String> = list(&items).map(|item| what(&item["ref"])).collect();
        found.sort();
        found.dedup();
        last = Some((call, found));
        if *product == "wmh" {
            let (call, found) = last.as_ref().ok_or("変化がない")?;
            t.check(CHECKS[2], call, json!(found), json!(["task@1"]));
        }
    }
    let (call, found) = last.ok_or("変化がない")?;
    let expected = json!(["knowledge@1", "proposal@1"]);
    t.check(CHECKS[3], &call, json!(found), expected);
    t.check(
        CHECKS[1],
        &call,
        json!(gone),
        json!(["not_found", "not_found"]),
    );
    let files: Value = json!(t.holding(SECRET)?);
    let told = json!([told.contains(&true), files]);
    t.check(CHECKS[4], &call, told, json!([false, []]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let row = |name: &str, product: &str| json!({"name": name, "product": product, "op": "redact", "do": "stop_before"});
    // 戻す前の内容の控えに、秘密が残る。
    let copies = [
        "data/cosmos/main/ocean/backups/kbp-*.sqlite3",
        "data/cosmos/main/underworld/backups/wmh-*.sqlite3",
    ];
    let unguarded = Unguarded::new("消さない")
        .fault(&["wmhで消す"], row("WMHで消さない", "wmh"))
        .fault(&["kbpで消す"], row("KBPで消さない", "kbp"))
        .falls(CHECKS[2], json!([]))
        .falls(CHECKS[3], json!([]))
        .falls(CHECKS[4], json!([false, copies]));
    let title = "控えの後に作った作業と知識の本文を消してから、その控えに戻す";
    Scenario::draft("S8-redact-after", &["IGK-1", "IGK-5"], title)
        .allow(proposing("知識の案"))
        .uses(&["wmh", "kbp"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(steps)
}
