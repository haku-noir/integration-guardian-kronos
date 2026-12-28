//! 秘密を消した後に作り直した写しは、元の製品を控えに戻しても残る（IGK-5、約束の5章「`resync` を
//! 受けた側」の下書き、枝 `work/r16`）。戻すと、KBPは済んだ `redacted` を初めから読み直す。約束は、消した
//! 時刻より後に作った写しを「残してよい」とし、KBPの `docs/detail.md` は、消した日時より前に写した
//! ものだけを原本と照らす。
//!
//! **KBP `d7a304a` は、戻した後に初めから読まないので、守りを外す行が起きず、無効になる。**
//!
//! 守りを外すと、中継役が `redacted` の時刻を先の日付に書き換える。消した後の題を写した抜粋は、題が
//! その後に替わっているので、原本と合わずに消える。版の文を写した抜粋は、原本と合うので残る。

use std::time::Duration;

use serde_json::{Value, json};

use crate::actor::list;
use crate::adoption::DRAFT;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{first, proposing};
use crate::trial::{Call, Step, Trial};

const SECRET: &str = "架空の合言葉は鴇浅葱";
const CHECKS: [&str; 3] = [
    "消した秘密を写した抜粋は、戻した後も消えたまま",
    "消した後の版の文と、古い版に残った文を写した抜粋は、戻した後も残る",
    "消した後の題を写した抜粋は、題がまた替わった後に戻しても残る",
];

/// 知識を開いて見える抜粋。
fn excerpts(call: &Call) -> Step<Value> {
    let data = call.reply()?["data"].clone();
    let items = list(&data["parts"]).flat_map(|part| list(&part["items"]));
    let texts = items.filter_map(|item| item.get("excerpt").cloned());
    Ok(Value::Array(texts.collect()))
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let person = &stage.person;
    let ask = person.ask("wmh", "文書を作る", &["doc", "add"]);
    let body = format!("残る一行目の文\n合言葉は {SECRET}");
    let input = json!({"title": "架空の手順", "body": body, "state": "current"});
    let doc = first(&stage.change(ask.input(input))?, "doc")?;
    let ask = person.ask("wmh", "作業を作る", &["task", "add"]);
    let input = json!({"title": format!("架空の段取り {SECRET}"), "purpose": "架空の目的",
                       "scope": "架空の範囲", "conditions": ["架空の条件"],
                       "assignee": stage.lead, "ready": true});
    let task = first(&stage.change(ask.input(input))?, "task")?;
    let excerpt = |name: &str, of: &str, quoted: &str| -> Step<String> {
        let evidence = format!("{of} | 裏付け | 二次資料 | {quoted}");
        let text = DRAFT
            .replace("title: 架空の知識", &format!("title: 架空の知識{name}"))
            .replace("evidence: []", &format!("evidence: [\"{evidence}\"]"));
        let made = stage.proposal(&format!("知識{name}の案"), &text)?;
        stage.accepted(&format!("知識{name}を採用する"), &made)
    };
    let secret = excerpt("甲", &format!("{doc}@1"), &format!("合言葉は {SECRET}"))?;
    let words = ["redact", "--match", "-", "--reason", "架空の訳"];
    let ask = person.ask("wmh", "消す", &words);
    ask.op(&t.id()).stdin(SECRET).run()?.succeeded()?;
    // PCの時計の刻みで、消した時刻と写した時刻が同じにならないようにする。
    std::thread::sleep(Duration::from_secs(2));

    // 消した後に、秘密のない写しを作る。
    let edit = |kind: &str, label: &str, on: &str, input: Value| -> Step<()> {
        let ask = person.ask("wmh", &format!("{label}の前"), &["show", on]);
        let rev = ask.run()?.reply()?["data"]["items"][0]["rev"].to_string();
        let verb = if kind == "doc" { "revise" } else { "edit" };
        let ask = person.ask("wmh", label, &[kind, verb, on, "--expect", &rev]);
        stage.change(ask.input(input))?;
        Ok(())
    };
    let body = json!({"body": "残る一行目の文\n作り直した行の文"});
    edit("doc", "版を作り直す", &doc, body)?;
    let remade = excerpt("乙", &format!("{doc}@2"), "作り直した行の文")?;
    let kept = excerpt("丙", &format!("{doc}@1"), "残る一行目の文")?;
    let title = json!({"title": "作り直した題の文"});
    edit("task", "題を作り直す", &task, title)?;
    let titled = excerpt("戊", &format!("{task}@1"), "作り直した題の文")?;
    let title = json!({"title": "さらに替えた題の文"});
    edit("task", "題をもう一度替える", &task, title)?;

    let backup = stage.backup("wmh")?;
    let restored = stage.restore_from("wmh", "WMHを戻す", json!({ "backup": backup }))?;
    restored.succeeded()?;
    // 人の読みでは、KBPは変化を読まないので、先にAIが開く。
    let agent = t.agent("claude", &stage.lead)?;
    let mut seen = Vec::new();
    let mut last = None;
    for (name, on) in [
        ("甲", &secret),
        ("乙", &remade),
        ("丙", &kept),
        ("戊", &titled),
    ] {
        let words = ["open", on, "--level", "4"];
        let ai = agent.ask("kbp", &format!("AIが{name}を開く"), &words);
        let ai = ai.run()?;
        let ask = person.ask("kbp", &format!("人が{name}を開く"), &words);
        let call = ask.run()?;
        seen.push(json!([excerpts(&ai)?, excerpts(&call)?]));
        last = Some(call);
    }
    let last = last.ok_or("呼び出しがない")?;
    let both = |text: &str| json!([[text], [text]]);
    t.check(CHECKS[0], &last, seen[0].clone(), both("［消去］"));
    let expected = json!([both("作り直した行の文"), both("残る一行目の文")]);
    t.check(CHECKS[1], &last, json!(seen[1..3]), expected);
    t.check(CHECKS[2], &last, seen[3].clone(), both("作り直した題の文"));
    Ok(())
}

pub fn scenario() -> Scenario {
    // 守りを外す前の比べ方を、戻しより前で終える。結果は変えない。
    let wait = json!({"name": "戻しを1ミリ秒待たせる", "product": "wmh",
                      "op": "backup restore", "do": "delay", "when": "call", "ms": 1});
    let later = json!({"name": "消した時刻を先にする", "product": "wmh", "op": "changes",
                       "contains": "redacted,visibility", "do": "rewrite_reply", "times": "all",
                       "set": {"$.data.items[*].at": "2099-01-01T00:00:00.000Z"}});
    let gone = json!([["［消去］"], ["［消去］"]]);
    let unguarded = Unguarded::new("消した時刻を、写した時刻より後にする")
        .fault(&["WMHを戻す"], wait)
        .fault(&[BY_PRODUCT], later)
        .falls(CHECKS[2], gone);
    let title = "消した後に作り直した写しは、元を控えに戻しても残る";
    let mut draft = Scenario::draft("S8-kbp-remade-after", &["IGK-5"], title);
    for label in ["知識甲の案", "知識乙の案", "知識丙の案", "知識戊の案"] {
        draft = draft.allow(proposing(label));
    }
    draft
        .uses(&["wmh", "kbp"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(steps)
}
