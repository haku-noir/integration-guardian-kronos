//! ACZの控えの組のうち、KBPの分が欠けた組を戻すことと、`--only` で一部だけを選んで戻すこと（IGK-1・3、
//! 設計のS8の「3製品を一緒に」）。
//!
//! 期待の値は、約束の `ACZ-IO.md`「控えの組」から書く。欠けた製品は、組の控えより前の、いちばん近い控えで
//! 戻し、承知（`--accept-loss`）が要る。`acz` を選ばなければ、ACZの項目は `null`。
//!
//! 欠けた組は、前の組の直後に作る。前の控えより後に戻しを行わないので、戻す直前の退避の写しは選ばれない。
//!
//! 守りを外すと、`--accept-loss` を付けたまま送り、`--only wmh` にKBPを足す。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_erasing::planted_with;
use crate::acz_linked::{indexing_acz, knowledge, timed};
use crate::acz_restore::outcome;
use crate::acz_set_restored::{copies, seen};
use crate::desk::fine;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::sends::proposing;
use crate::trial::{Call, Step, Trial};

const CHECKS: [&str; 4] = [
    "KBPの欠けた組は、前の控えで戻すことと、その時刻と、承知が要ることを示す",
    "`--accept-loss` がなければ、どの製品も戻さずに断る",
    "承知すれば、KBPは前の控えの時点、WMHとACZは組の時点になる",
    "`--only wmh` は、WMHだけを戻し、ACZの項目は `null`",
];
/// `acz` を選ばなければ `null` になる項目。
const OWN: [&str; 11] = [
    "changed",
    "complete",
    "lost_results",
    "lost_threads",
    "lost_turns",
    "numbers",
    "position",
    "previous_place",
    "reapplied",
    "repositories",
    "unsure",
];

/// 組の記録の、`product` の分。
fn part(call: &Call, data: &str, product: &str) -> Step<Value> {
    let reply = call.reply()?;
    let found = list(&reply["data"][data]["products"]).find(|one| one["product"] == product);
    Ok(found.cloned().unwrap_or_default())
}

fn steps(t: &Trial) -> Step<()> {
    let (desk, a, first, stage, task) = planted_with(t, &[], |stage, _| {
        let task = stage.task_for("作業を作る", "架空の目的一")?;
        Ok(task.split('@').next().unwrap_or_default().to_owned())
    })?;
    let (admin, person) = (stage.admin.as_str(), &stage.person);
    let acz = |label: &str, words: &[&str], op: &str| -> Step<Call> {
        t.person("").ask("acz", label, words).op(op).run()
    };
    let words = ["backup", "create", "--as", admin];
    let second = acz("KBPの欠けた組を作る", &words, &t.id())?.succeeded()?;
    let id = |call: &Call| -> Step<String> {
        let id = call.reply()?["data"]["backup"]["id"].clone();
        Ok(id.as_str().ok_or("控えの番号がない")?.to_owned())
    };
    let (first_id, second_id) = (id(&first)?, id(&second)?);
    let missing = part(&second, "backup", "kbp")?["missing"].clone();

    // 控えの後に、戻すと変わるものを作る。
    let edit = |label: &str, rev: &str, purpose: &str| -> Step<()> {
        let words = ["task", "edit", &task, "--expect", rev];
        let ask = person.ask("wmh", label, &words).op(&t.id());
        ask.input(json!({ "purpose": purpose }))
            .run()?
            .succeeded()?;
        Ok(())
    };
    edit("版2を作る", "1", "架空の目的二")?;
    let later = knowledge(&stage, "乙", "架空の知識乙", "別", "normal")?;
    fine(&desk.send("控えの後の入力", &a, &t.id(), "架空の控えの後の入力")?)?;
    desk.ended("控えの後の入力の応答の終わり", &a)?;
    desk.kill()?;

    let restore = |label: &str, id: &str, extra: &[&str]| -> Step<Call> {
        let own = ["backup", "restore", id, "--as", admin];
        acz(label, &[own.as_slice(), extra].concat(), &t.id())
    };
    let all = ["--only", "wmh,kbp,acz"];
    let none = restore("欠けた組の指定なし", &second_id, &[])?;
    let dry = restore("欠けた組を試す", &second_id, &[all[0], all[1], "--dry-run"])?;
    let told = none.reply()?["error"]["message"].clone();
    let told = told.as_str().ok_or("断りの文がない")?;
    // 断りの文には控えの時刻と何分前かが入るので、覚えさせる。
    t.learn(told);
    let earlier = part(&first, "backup", "kbp")?;
    let at = earlier["at"].as_str().ok_or("前のKBPの控えの時刻がない")?;
    // 承知なしの断り文にも前の控えの作成時刻が入る。実際の作成時刻と一致する分だけをそろえる。
    t.learn(at);
    let tried = list(&dry.reply()?["data"]["products"])
        .find(|one| one["product"] == "kbp")
        .cloned()
        .unwrap_or_default();
    let tried = json!([
        tried["in_set"],
        tried["backup"]["id"] == earlier["id"],
        tried["accept_loss"]
    ]);
    let shown = json!([missing, outcome(&none)?, told.contains(at), tried]);
    let expected = json!(["busy", "invalid_input", true, [false, true, true]]);
    t.check(CHECKS[0], &dry, shown, expected);

    let later_turn = format!("acz:thread/{}#turn=2", a.id());
    let state = |when: &str| seen(t, person, when, [&task, &later, &later_turn]);
    let extra = [all[0], all[1], "--accept-loss"];
    let refused = restore("承知なしで戻す", &second_id, &extra)?;
    let called = json!([t.relayed("wmh", "restore")?, t.relayed("kbp", "restore")?]);
    let (call, unchanged) = state("承知なしの後")?;
    let told = json!([outcome(&refused)?, called, unchanged]);
    let expected = json!(["blocked", [0, 0], ["架空の目的二", "ok", "ok"]]);
    t.check(CHECKS[1], &call, told, expected);

    let accepted = restore("承知して戻す", &second_id, &extra)?;
    let (call, after) = state("承知の後")?;
    let told = json!([outcome(&accepted)?, after]);
    let expected = json!(["ok", ["架空の目的一", "not_found", "lost"]]);
    t.check(CHECKS[2], &call, told, expected);

    // 一部だけを戻す前に、WMHとKBPを変える。
    let shown = person.ask("wmh", "戻した後の版", &["show", &task]).run()?;
    let rev = shown.reply()?["data"]["items"][0]["rev"].to_string();
    edit("戻した後の版を作る", &rev, "架空の目的三")?;
    let newest = knowledge(&stage, "丁", "架空の知識丁", "別", "normal")?;
    let part_only = restore("WMHだけ戻す", &first_id, &["--only", "wmh"])?;
    let data = part_only.reply()?["data"].clone();
    let names: Vec<Value> = list(&data["products"])
        .map(|one| one["product"].clone())
        .collect();
    let empty = OWN.iter().all(|name| data[*name].is_null());
    let (_, after) = seen(t, person, "WMHだけの後", [&task, &newest, &later_turn])?;
    let told = json!([outcome(&part_only)?, names, empty, after[0], after[1]]);
    let expected = json!(["ok", ["wmh"], true, "架空の目的一", "ok"]);
    t.check(CHECKS[3], &part_only, told, expected);
    copies(t, person, "終わり")?;
    Ok(())
}

pub fn scenario() -> Scenario {
    let refused = json!({"name": "KBPの控えを断る", "product": "kbp", "op": "backup create",
                         "nth": 3, "do": "refuse", "code": "busy"});
    // 承知のない戻しは、中継役が `--accept-loss` を落として作る。守りを外すと、落とさない。
    let dropped = json!({"name": "承知を落とす", "product": "acz", "op": "backup restore",
                         "contains": "--accept-loss", "do": "rewrite_call",
                         "args": {"remove": ["--accept-loss"]}});
    let widened = json!({"name": "KBPも選ぶ", "product": "acz", "op": "backup restore",
                         "nth": 5, "do": "rewrite_call", "args": {"set": {"--only": "wmh,kbp"}}});
    // 守りを外す前の比べ方を、承知のない戻しより前で終える。結果は変えない。
    let wait = json!({"name": "指定なしを1ミリ秒待たせる", "product": "acz",
                      "op": "backup restore", "do": "delay", "when": "call", "ms": 1});
    let unguarded = Unguarded::new("承知を付けたまま送り、`--only wmh` にKBPを足す")
        .without("承知を落とす")
        .fault(&["欠けた組の指定なし"], wait)
        .fault(&["WMHだけ戻す"], widened)
        .falls(
            CHECKS[1],
            json!(["ok", [1, 1], ["架空の目的一", "not_found", "lost"]]),
        )
        .falls(
            CHECKS[3],
            json!(["ok", ["wmh", "kbp"], true, "架空の目的一", "not_found"]),
        );
    let title = "欠けた組は承知するまで戻らず、一部を選んだ戻しは、ほかの製品を戻さない";
    let mut draft = Scenario::draft("S8-acz-set-partial", &["IGK-1", "IGK-3"], title);
    for label in ["知識乙の案", "知識丁の案"] {
        draft = draft.allow(proposing(label));
    }
    indexing_acz(timed(draft))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&CHECKS)
        .fault(&[BY_PRODUCT], refused)
        .fault(&["承知なしで戻す"], dropped)
        .unguarded(unguarded)
        .steps(steps)
}
