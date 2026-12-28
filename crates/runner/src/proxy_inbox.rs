//! 利用者の番の、代理の記録の行に、発端と、記録した操作の `op` が付くこと（`S3-proxy-inbox`、IGK-7）。
//!
//! 期待の値は、約束 `0.9-r15` の `WMH-IO.md` の「`inbox` の種類」と、約束の3章から書く。発端は、
//! `codex` に送れない作業にする。`codex` に送れるものだけを読むと、発端は `null` になり、`hidden`
//! に示される。
//!
//! 守りを外すと、発端の作業を厳しくせず、記録する操作のIDを、中継役が新しくする。

use serde_json::{Value, json};

use crate::actor::list;
use crate::collections::deny;
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::first;
use crate::trial::{Call, Step, Trial};

const CHECKS: [&str; 3] = [
    "代理の行に、渡した発端と、記録した操作の op が付き、record とは別",
    "op は、history の同じ操作と同じ値",
    "codex には、送れない発端を null にして、hidden に示す",
];

/// `on` の代理の行。
fn row(call: &Call, on: &str) -> Step<Value> {
    let data = call.reply()?["data"].clone();
    let mine = |item: &&Value| {
        let at = item["ref"].as_str().unwrap_or_default();
        item["kind"] == "proxy_review" && at.split('@').next() == Some(on)
    };
    let found = list(&data["items"]).find(mine).cloned();
    found.ok_or_else(|| format!("代理の行がない: {data}"))
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, false)?;
    let task = |label: &str, title: &str| -> Step<String> {
        let ask = stage.person.ask("wmh", label, &["task", "add"]);
        let input = json!({"title": title, "purpose": "架空の目的", "scope": "架空の範囲",
                           "conditions": ["架空の条件"], "assignee": stage.lead, "ready": true});
        first(&stage.change(ask.input(input))?, "task")
    };
    let origin = task("発端の作業を作る", "架空の発端")?;
    let words = ["visibility", &origin];
    let ask = stage.person.ask("wmh", "発端を厳しくする", &words);
    stage.change(ask.input(json!({"ai": deny(&["codex"]), "reason": "架空の訳"})))?;
    let on = task("作業を作る", "架空の作業")?;
    stage.change(stage.agent.ask("wmh", "引き受ける", &["task", "take", &on]))?;
    let ask = stage.agent.ask("wmh", "報告する", &["run", "report", &on]);
    let input = json!({"result": "succeeded", "summary": "架空の要点", "body": "架空の報告"});
    let report = first(&stage.change(ask.input(input))?, "report")?;
    let shown = stage.person.ask("wmh", "作業を読む", &["show", &on]);
    let rev = shown.run()?.whole()?["data"]["items"][0]["rev"].to_string();

    let ask = stage
        .person
        .ask("wmh", "記録する担当を足す", &["actor", "add"]);
    let input = json!({"name": "記録する担当", "kind": "agent"});
    let other = first(&stage.change(ask.input(input))?, "actor")?;
    let recorder = t.agent("claude", &other)?;
    let words = ["task", "accept", &on, "--expect", &rev, "--decided-by"];
    let given = [&stage.admin, "--source", &origin];
    let words = [&words[..], &given].concat();
    let sent = t.id();
    let ask = recorder.ask("wmh", "代理の受入", &words).op(&sent);
    ask.input(json!({ "report": report })).run()?.succeeded()?;

    let ask = stage.person.ask("wmh", "利用者の番", &["inbox"]);
    let inbox = ask.run()?;
    let item = row(&inbox, &on)?;
    let source = item["source"].as_str().map(|at| at.split('@').next()) == Some(Some(&origin));
    let seen = json!([
        source,
        item["op"] == sent.as_str(),
        item["op"] != item["record"]
    ]);
    t.check(CHECKS[0], &inbox, seen, json!([true, true, true]));
    let history = stage.person.ask("wmh", "作業の履歴", &["history", &on]);
    let history = history.run()?;
    let events = history.whole()?["data"]["events"].clone();
    // 受入は、作業の履歴では、状態の移り変わりに出る。
    let same = list(&events).filter(|one| one["op"] == item["op"]);
    let same: Vec<Value> = same.map(|one| json!([one["to"], one["proxy"]])).collect();
    let expected = json!([["done", "unreviewed"]]);
    t.check(CHECKS[1], &history, json!(same), expected);

    let ask = stage
        .person
        .ask("wmh", "codexに送れる番", &["inbox", "--for", "ai:codex"]);
    let narrowed = ask.unset("WMH_FOR").run()?;
    let item = row(&narrowed, &on)?;
    let at = match item["source"].as_str() {
        Some(at) if at.split('@').next() == Some(&origin) => json!("発端"),
        _ => item["source"].clone(),
    };
    let seen = json!([at, item["hidden"]]);
    t.check(CHECKS[2], &narrowed, seen, json!([null, ["source"]]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let title = "代理の記録の番の行に、発端と op が付き、送れない発端は伏せられる";
    let fresh = json!({"name": "操作IDを新しくする", "product": "wmh", "op": "task accept",
                       "do": "rewrite_call", "args": {"set": {"--op": "new"}}});
    let open = json!({"name": "発端を厳しくしない", "product": "wmh", "op": "visibility",
                      "do": "rewrite_call", "input": {"set": {"$.ai": {"all": "allow"}}}});
    let unguarded = Unguarded::new("発端を厳しくせず、記録する操作のIDを新しくする")
        .fault(&["代理の受入"], fresh)
        .fault(&["発端を厳しくする"], open)
        .falls(CHECKS[0], json!([true, false, true]))
        .falls(CHECKS[2], json!(["発端", null]));
    let draft = Scenario::draft("S3-proxy-inbox-wmh", &["IGK-7"], title).uses(&["wmh"]);
    draft.checks(&CHECKS).unguarded(unguarded).steps(steps)
}
