//! シナリオの一覧。

use serde_json::{Value, json};

use crate::actor::{Entries, Person, named};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::trial::{Step, Trial};

pub fn all() -> Vec<Scenario> {
    vec![capture_reply_lost()]
}

/// 変更の返事にある、初めの対象の参照。
fn made(reply: &Value) -> Value {
    reply["data"]["items"][0]["ref"].clone()
}

/// WMHとKBPの領域を作り、つなぐ。管理者と、投入するエージェントの担当を返す。
pub fn set_up(t: &Trial) -> Step<(String, String)> {
    let text = |value: &Value| {
        let found = value.as_str().map(str::to_owned);
        found.ok_or_else(|| format!("担当の参照がない: {value}"))
    };
    let change = |who: &Person, product, label: &str, words: &[&str], input| {
        let ask = who.ask(product, label, words).op(&t.id()).input(input);
        ask.run()?.succeeded()?.reply()
    };
    let nobody = t.person("");
    let input = json!({"admin_name": "架空の利用者"});
    let reply = change(&nobody, "wmh", "WMHを作る", &["init"], input)?;
    let admin = text(&reply["data"]["admin"])?;
    let person = t.person(&admin);
    let add = |name: &str, kind: &str| {
        let input = json!({"name": name, "kind": kind});
        text(&made(&change(
            &person,
            "wmh",
            name,
            &["actor", "add"],
            input,
        )?))
    };
    let automation = add("KBPの自動処理", "automation")?;
    let agent = add("架空の担当", "agent")?;
    let input = json!({"admin": admin, "automation": automation});
    change(&nobody, "kbp", "KBPを作る", &["init"], input)?;
    Ok((admin, agent))
}

/// IGK-3：投入の返事が届かず、同じ操作IDで送り直しても、投入は1件だけ残る。
pub fn capture_reply_lost() -> Scenario {
    Scenario::draft(
        "S7-capture-reply",
        &["IGK-3"],
        "投入を保存した後、返事の前に落ちて、送り直す",
    )
    .uses(&["wmh", "kbp"])
    .fault(
        &["1回目"],
        json!({"name": "返事を捨てる", "product": "kbp", "op": "capture", "do": "drop_reply"}),
    )
    .checks(&[
        "1回目の後の投入",
        "1回目の投入の中身",
        "送り直しが成功した",
        "最初と同じ返事",
        "送り直しの後の投入",
        "1回目の投入の中身が変わらない",
        "送り直しの投入の中身",
        "送り直しの後の一覧",
        "resolve と show の答えの違い",
        "show と links の発端の違い",
    ])
    .unguarded(
        Unguarded::new("送り直しの操作IDを新しくする")
            .fault(
                &["送り直し"],
                json!({"name": "操作IDを作り直す", "product": "kbp", "op": "capture", "nth": 2,
                       "do": "rewrite_call", "args": {"set": {"--op": "new"}}}),
            )
            .falls("最初と同じ返事", false)
            // Aは1回目の投入、Bは送り直しで増えた投入。
            .falls("送り直しの後の投入", json!(["A", "B"]))
            .falls("送り直しの後の一覧", json!(["A", "B"])),
    )
    .steps(|t| {
        let (admin, lead) = set_up(t)?;
        let (agent, person) = (t.agent("claude", &lead)?, t.person(&admin));
        let (op, source) = (t.id(), agent.source());
        let body = "架空の気づき";
        let send = |label| {
            let ask = agent.ask("kbp", label, &["capture"]).op(&op);
            ask.input(json!({ "body": body })).run()
        };
        let content = |entries: &Entries, entry: &Value| {
            let entry = entry.as_str().unwrap_or_default();
            entries.saved.get(entry).cloned()
        };

        // 返事は届かない。製品が出した返事を、中継役の記録から読む。
        let first = send("1回目")?.real_reply()?;
        let a = made(&first);
        let before = person.entries("1回目の後", &source)?;
        let names = named(before.saved.keys(), &[("A", &a)]);
        t.check("1回目の後の投入", &before.links, names, json!(["A"]));
        let kept = content(&before, &a);
        let sent = Some((body.to_owned(), json!(source)));
        t.check("1回目の投入の中身", &before.links, kept == sent, true);

        let again = send("送り直し")?;
        let reply = again.reply()?;
        t.check("送り直しが成功した", &again, reply["ok"].clone(), true);
        t.check("最初と同じ返事", &again, reply == first, true);

        let after = person.entries("送り直しの後", &source)?;
        let b = made(&reply);
        let names = [("A", &a), ("B", &b)];
        let saved = named(after.saved.keys(), &names);
        t.check("送り直しの後の投入", &after.links, saved, json!(["A"]));
        let same = content(&after, &a) == kept;
        t.check("1回目の投入の中身が変わらない", &after.links, same, true);
        let same = content(&after, &b) == sent;
        t.check("送り直しの投入の中身", &after.links, same, true);
        let listed = named(&after.listed, &names);
        t.check("送り直しの後の一覧", &after.links, listed, json!(["A"]));
        let split = named(before.split.iter().chain(&after.split), &names);
        t.check(
            "resolve と show の答えの違い",
            &after.links,
            split,
            json!([]),
        );
        let differ = before.sources_differ.iter().chain(&after.sources_differ);
        let differ = named(differ, &names);
        t.check(
            "show と links の発端の違い",
            &after.links,
            differ,
            json!([]),
        );
        Ok(())
    })
}
