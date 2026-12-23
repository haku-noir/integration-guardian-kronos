//! シナリオの一覧。

use serde_json::json;

use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::ulid;

const PERSON: &str = "wmh:actor/01QAP30VM0M9AH7HZ0YVNAG2HK";
const LEAD: &str = "wmh:actor/01QAP36BD0GTZ9MNBP5MRPMC16";

pub fn all() -> Vec<Scenario> {
    vec![capture_reply_lost()]
}

/// IGK-3：投入の返事が届かず、同じ操作IDで送り直しても、投入は1件だけ残る。
pub fn capture_reply_lost() -> Scenario {
    Scenario::draft(
        "S7-capture-reply",
        &["IGK-3"],
        "投入を保存した後、返事の前に落ちて、送り直す",
    )
    .uses(&["kbp"])
    .fault(
        &["1回目"],
        json!({"name": "返事を捨てる", "product": "kbp", "op": "capture", "do": "drop_reply"}),
    )
    .checks(&["残った投入の数", "最初と同じ返事"])
    .unguarded(
        Unguarded::new("送り直しの操作IDを新しくする")
            .fault(
                &["送り直し"],
                json!({"name": "操作IDを作り直す", "product": "kbp", "op": "capture", "nth": 2,
                       "do": "rewrite_call", "args": {"set": {"--op": "new"}}}),
            )
            .falls("残った投入の数", 2)
            .falls("最初と同じ返事", false),
    )
    .steps(|t| {
        let (agent, person) = (t.agent("claude", LEAD)?, t.person(PERSON));
        let op = ulid::new();
        let send = |label| {
            let ask = agent.ask("kbp", label, &["capture"]).op(&op);
            ask.input(json!({"body": "架空の気づき"})).run()
        };
        // 返事は届かない。保存されたことは、中継役の記録で分かる。
        let first = send("1回目")?;
        let again = send("送り直し")?;
        let same = again.reply()? == first.real_reply()?;
        t.check("最初と同じ返事", &again, same, true);

        // 1件の投入が、発端と本文の元の2行で出ることがあるので、参照の種類を数える。
        let links = person.ask("kbp", "数える", &["links", &agent.source()]);
        let links = links.run()?;
        let count = links.distinct_refs("kbp:entry/")?;
        t.check("残った投入の数", &links, count, 1);
        Ok(())
    })
}
