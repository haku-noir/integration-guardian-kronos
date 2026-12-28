//! 利用者の番の、代理の記録の行に、発端と、記録した操作の `op` が付くこと（`S3-proxy-inbox`、IGK-7）。
//!
//! 期待の値は、約束 `0.9-r15` の `WMH-IO.md` と `KBP-IO.md` の「`inbox` の種類」と、約束の3章から書く。
//! WMHは作業の受入、KBPは変更案の採用を、代わりに記録する。発端は、`codex` に送れない作業にする。`codex` に送れるものだけを読むと、発端は `null` になり、`hidden`
//! に示される。
//!
//! KBPの `inbox` は、人が本人として行うときだけ返す（KBPの `docs/detail.md`）ので、伏せる確かめは
//! WMHだけで見る。
//!
//! 守りを外すと、発端の作業を厳しくせず、記録する操作のIDを、中継役が新しくする。

use serde_json::{Value, json};

use crate::actor::list;
use crate::collections::deny;
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{first, proposing, to_accept};
use crate::trial::{Call, Step, Trial};

const TARGET: &str = "代理の対象";
const SENT: &str = "代理の記録を送る";
const CHECKS: [&str; 3] = [
    "代理の行に、渡した発端と、記録した操作の op が付き、record とは別",
    "op は、製品が残した同じ操作と同じ値",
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

fn steps(t: &Trial, product: &'static str) -> Step<()> {
    let stage = Stage::new(t, product == "kbp")?;
    let ask = stage
        .person
        .ask("wmh", "発端の作業を作る", &["task", "add"]);
    let input = json!({"title": "架空の発端", "purpose": "架空の目的"});
    let origin = first(&stage.change(ask.input(input))?, "task")?;
    let words = ["visibility", &origin];
    let ask = stage.person.ask("wmh", "発端を厳しくする", &words);
    stage.change(ask.input(json!({"ai": deny(&["codex"]), "reason": "架空の訳"})))?;
    let (on, words, input) = to_accept(&stage, product, TARGET)?;

    let ask = stage
        .person
        .ask("wmh", "記録する担当を足す", &["actor", "add"]);
    let added = json!({"name": "記録する担当", "kind": "agent"});
    let other = first(&stage.change(ask.input(added))?, "actor")?;
    let recorder = t.agent("claude", &other)?;
    let mut words: Vec<&str> = words.split(' ').collect();
    words.extend(["--decided-by", &stage.admin, "--source", &origin]);
    let sent = t.id();
    let ask = recorder.ask(product, SENT, &words).op(&sent);
    ask.input(input).run()?.succeeded()?;

    let ask = stage.person.ask(product, "利用者の番", &["inbox"]);
    let inbox = ask.run()?;
    let item = row(&inbox, &on)?;
    let source = item["source"].as_str().map(|at| at.split('@').next()) == Some(Some(&origin));
    let seen = json!([
        source,
        item["op"] == sent.as_str(),
        item["op"] != item["record"]
    ]);
    t.check(CHECKS[0], &inbox, seen, json!([true, true, true]));
    // WMHの受入は、作業の履歴の状態の移り変わりに、KBPの採用は、変更案の判断に出る。
    let words: &[&str] = match product {
        "kbp" => &["proposal", "show", &on],
        _ => &["history", &on],
    };
    let kept = stage.person.ask(product, "残った操作", words).run()?;
    let data = kept.whole()?["data"].clone();
    let (rows, what, done) = match product {
        "kbp" => (&data["decisions"], "result", "accepted"),
        _ => (&data["events"], "to", "done"),
    };
    let same = list(rows).filter(|one| one["op"] == item["op"]);
    let same: Vec<Value> = same.map(|one| json!([one[what], one["proxy"]])).collect();
    let expected = json!([[done, "unreviewed"]]);
    t.check(CHECKS[1], &kept, json!(same), expected);

    if product == "kbp" {
        return Ok(());
    }
    let ask = stage
        .person
        .ask(product, "codexに送れる番", &["inbox", "--for", "ai:codex"]);
    let reader = format!("{}_FOR", product.to_ascii_uppercase());
    let narrowed = ask.unset(&reader).run()?;
    let item = row(&narrowed, &on)?;
    let at = match item["source"].as_str() {
        Some(at) if at.split('@').next() == Some(&origin) => json!("発端"),
        _ => item["source"].clone(),
    };
    let seen = json!([at, item["hidden"]]);
    t.check(CHECKS[2], &narrowed, seen, json!([null, ["source"]]));
    Ok(())
}

pub fn wmh() -> Scenario {
    scenario("S3-proxy-inbox-wmh", "wmh", "task accept", &["wmh"])
}

pub fn kbp() -> Scenario {
    scenario(
        "S3-proxy-inbox-kbp",
        "kbp",
        "proposal accept",
        &["wmh", "kbp"],
    )
}

fn scenario(id: &'static str, product: &'static str, op: &str, uses: &[&'static str]) -> Scenario {
    let title = "代理の記録の番の行に、発端と op が付き、送れない発端は伏せられる";
    let fresh = json!({"name": "操作IDを新しくする", "product": product, "op": op,
                       "do": "rewrite_call", "args": {"set": {"--op": "new"}}});
    let open = json!({"name": "発端を厳しくしない", "product": "wmh", "op": "visibility",
                      "do": "rewrite_call", "input": {"set": {"$.ai": {"all": "allow"}}}});
    let mut unguarded = Unguarded::new("発端を厳しくせず、記録する操作のIDを新しくする")
        .fault(&[SENT], fresh)
        .falls(CHECKS[0], json!([true, false, true]));
    let mut draft = Scenario::draft(id, &["IGK-7"], title).uses(uses);
    let mut checks = &CHECKS[..];
    if product == "kbp" {
        draft = draft.allow(proposing("代理の対象変更案を出す"));
        checks = &CHECKS[..2];
    } else {
        unguarded = unguarded
            .fault(&["発端を厳しくする"], open)
            .falls(CHECKS[2], json!(["発端", null]));
    }
    draft
        .checks(checks)
        .unguarded(unguarded)
        .steps(move |t| steps(t, product))
}
