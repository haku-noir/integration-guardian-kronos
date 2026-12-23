//! シナリオの一覧。

use serde_json::{Value, json};

use crate::plan::Unguarded;
use crate::scenario::Scenario;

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
    .checks(&[
        "1回目の後に残っている",
        "送り直しが成功した",
        "最初と同じ返事",
        "最初と同じ参照",
        "送り直しの後に残った投入の数",
        "返事の参照が一覧にある",
        "一覧にある投入の数",
    ])
    .unguarded(
        Unguarded::new("送り直しの操作IDを新しくする")
            .fault(
                &["送り直し"],
                json!({"name": "操作IDを作り直す", "product": "kbp", "op": "capture", "nth": 2,
                       "do": "rewrite_call", "args": {"set": {"--op": "new"}}}),
            )
            .falls("最初と同じ返事", false)
            .falls("最初と同じ参照", false)
            .falls("送り直しの後に残った投入の数", 2)
            .falls("一覧にある投入の数", 2),
    )
    .steps(|t| {
        let (agent, person) = (t.agent("claude", LEAD)?, t.person(PERSON));
        let (op, mark) = (t.id(), t.id());
        let send = |label| {
            let ask = agent.ask("kbp", label, &["capture"]).op(&op);
            ask.input(json!({"body": format!("架空の気づき {mark}")}))
                .run()
        };
        // 書き出しには、同じ投入が何か所かに出ることがあるので、1回目の後の数をもとにする。
        let saved = |label| {
            let (call, text) = person.export("kbp", label)?;
            Ok::<_, String>((call, text.matches(&mark).count()))
        };
        // 返事は届かない。保存されたことは、書き出したもので確かめる。
        let first = send("1回目")?;
        let (export, before) = saved("1回目の後に書き出す")?;
        t.check("1回目の後に残っている", &export, before > 0, true);

        let again = send("送り直し")?;
        let (first, reply) = (first.real_reply()?, again.reply()?);
        let of = |reply: &Value| reply["data"]["items"][0]["ref"].clone();
        t.check("送り直しが成功した", &again, reply["ok"].clone(), true);
        t.check("最初と同じ返事", &again, reply == first, true);
        t.check("最初と同じ参照", &again, of(&reply) == of(&first), true);

        let (export, after) = saved("送り直しの後に書き出す")?;
        let times = match before {
            1.. if after % before == 0 => json!(after / before),
            _ => json!([before, after]),
        };
        t.check("送り直しの後に残った投入の数", &export, times, 1);

        // 1件の投入が、発端と本文の元の2行で出ることがあるので、参照の種類を数える。
        let links = person.ask("kbp", "一覧", &["links", &agent.source()]);
        let links = links.run()?;
        let refs = links.refs("kbp:entry/")?;
        let shown = of(&reply).as_str().is_some_and(|r| refs.contains(r));
        t.check("返事の参照が一覧にある", &links, shown, true);
        t.check("一覧にある投入の数", &links, refs.len(), 1);
        Ok(())
    })
}
