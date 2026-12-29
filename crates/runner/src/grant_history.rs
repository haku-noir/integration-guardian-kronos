//! 任せた権利の中身（`grant`）が、履歴の任せた件と取り消した件に付き、引き取りには付かず、読めないAIには
//! 返らないこと（`S3-grant-history`、IGK-5・7）。
//!
//! 期待の値は、約束の `WMH-IO.md` の `history` の下書き（枝 `work/r16`）から書く。
//!
//! 守りを外すと、任せる中身の `may_delegate` を中継役が替え、引き取りを送らず、作業を厳しくしない。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_restore::outcome;
use crate::collections::deny;
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::first;
use crate::trial::{Step, Trial};

const CHECKS: [&str; 3] = [
    "任せた件と、取り消した件に、同じ中身の grant が付く",
    "引き取りの件には、grant が付かない",
    "codex には withheld で返し、権利の中身を出さない",
];

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, false)?;
    let person = &stage.person;
    // 引き取るものがあるように、管理者でない依頼者（エージェント）の作業にする。
    let owner = &stage.agent;
    let ask = owner.ask("wmh", "作業を作る", &["task", "add"]);
    let input = json!({"title": "架空の作業", "purpose": "架空の目的"});
    let task = first(&stage.change(ask.input(input))?, "task")?;
    let task = task.split('@').next().unwrap_or_default().to_owned();
    let ask = person.ask("wmh", "任せる相手を足す", &["actor", "add"]);
    let added = json!({"name": "任せる相手", "kind": "agent"});
    let to = first(&stage.change(ask.input(added))?, "actor")?;
    let ask = owner.ask("wmh", "作業を厳しくする", &["visibility", &task]);
    stage.change(ask.input(json!({"ai": deny(&["codex"]), "reason": "架空の訳"})))?;

    let [given, revoked, taken] = [t.id(), t.id(), t.id()];
    let ask = owner.ask("wmh", "権利を任せる", &["grant", "give", &task]);
    let input = json!({"right": "plan", "to": to, "may_delegate": false});
    let made = ask.op(&given).input(input).run()?.succeeded()?;
    let id = made.reply()?["data"]["grant"].clone();
    let id = id.as_str().ok_or("任せた権利の番号がない")?;
    let ask = owner.ask("wmh", "権利を取り消す", &["grant", "revoke"]);
    let input = json!({"grant": id, "reason": "架空の訳"});
    ask.op(&revoked).input(input).run()?.succeeded()?;
    let ask = owner.ask("wmh", "残る権利を任せる", &["grant", "give", &task]);
    stage.change(ask.input(json!({"right": "accept", "to": to})))?;
    // 守りを外すと送らないので、返事は読まない。
    let ask = person.ask("wmh", "権利を引き取る", &["grant", "take-over", &task]);
    ask.op(&taken).input(json!({})).run()?;

    let history = person.ask("wmh", "履歴", &["history", &task]).run()?;
    let events = history.whole()?["data"]["events"].clone();
    let of = |op: &str| -> Vec<&Value> {
        let rights = |event: &&Value| event["type"] == "rights" && event["op"] == op;
        list(&events).filter(rights).collect()
    };
    let shown = |op: &str| {
        let rows = of(op).into_iter().map(|event| {
            let grant = &event["grant"];
            json!([
                grant["id"] == id,
                grant["right"],
                grant["to"] == to.as_str(),
                grant["may_delegate"],
                grant["on_behalf_of"]
            ])
        });
        rows.collect::<Vec<_>>()
    };
    let same = json!([true, "plan", true, false, null]);
    let told = json!([shown(&given), shown(&revoked)]);
    t.check(CHECKS[0], &history, told, json!([[same], [same]]));
    let over = of(&taken);
    let with = over.iter().any(|event| event.get("grant").is_some());
    t.check(
        CHECKS[1],
        &history,
        json!([!over.is_empty(), with]),
        json!([true, false]),
    );

    let agent = t.agent("codex", &stage.lead)?;
    let asked = agent.ask("wmh", "codexの履歴", &["history", &task]).run()?;
    let reply = asked.reply()?.to_string();
    let told = json!([outcome(&asked)?, reply.contains(id) || reply.contains(&to)]);
    t.check(CHECKS[2], &asked, told, json!(["withheld", false]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let wider = json!({"name": "任せる中身を替える", "product": "wmh", "op": "grant give",
                       "do": "rewrite_call", "input": {"set": {"$.may_delegate": true}}});
    let unsent = json!({"name": "引き取らない", "product": "wmh", "op": "grant take-over",
                        "do": "stop_before"});
    let open = json!({"name": "作業を厳しくしない", "product": "wmh", "op": "visibility",
                      "do": "rewrite_call", "input": {"set": {"$.ai": {"all": "allow"}}}});
    let widened = json!([true, "plan", true, true, null]);
    let unguarded = Unguarded::new("任せる中身を替え、引き取らず、作業を厳しくしない")
        .fault(&["作業を厳しくする"], open)
        .fault(&["権利を任せる"], wider)
        .fault(&["権利を引き取る"], unsent)
        .falls(CHECKS[0], json!([[widened], [widened]]))
        .falls(CHECKS[1], json!([false, false]))
        .falls(CHECKS[2], json!(["ok", true]));
    let title = "任せた権利の中身は、任せた件と取り消した件に付き、読めないAIには返さない";
    Scenario::draft("S3-grant-history", &["IGK-5", "IGK-7"], title)
        .uses(&["wmh"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(steps)
}
