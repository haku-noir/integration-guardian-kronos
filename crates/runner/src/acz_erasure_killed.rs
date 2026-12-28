//! ACZが3製品を消している途中で落ちても、始め直した後に、済んだ、分からない、まだ、を言い分け、利用者の
//! 続きで本体と控えから消えること（IGK-3・5）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の11章「3製品から消す」から書く。落とす前に `unknown` と書くので、
//! 呼んだ製品は分からず、まだ呼んでいない製品は `waiting` になる。自動では続けない。
//!
//! 守りを外すと、始め直した後に続きを送らない。

use serde_json::json;

use crate::acz_erasing::{Erasing, everywhere, fault, kept, planted, states, unread};
use crate::acz_linked::timed;
use crate::place::pieces;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::sends::proposing;
use crate::trial::{Step, Trial};

const CHECKS: [&str; 6] = [
    "消す前は、どの語も3製品の本体と控えに残る",
    "始め直した後は、済んだ、分からない、まだ、を言い分ける",
    "続きの後は、どの消去も3製品とも済む",
    "続きは、落とす前に済んだ製品を呼び直さない",
    "終わった後、どの語も3製品の本体と控えに残らない",
    "画面の返事に、語が出ない",
];
/// 消すときの呼び名と、架空の語と、落とす所の行。
const WORDS: [(&str, &str, &str); 2] = [
    ("F", "朱鷺ノ環ハ鈍色崖", "KBPの返事で待たせる"),
    ("G", "玄鶴ノ鈴ハ浅葱沼", "WMHを呼ぶ前で待たせる"),
];

fn steps(t: &Trial) -> Step<()> {
    let words = WORDS.map(|(tag, word, _)| (tag, word));
    let (desk, talk, made) = planted(t, &words)?;
    desk.kill()?;
    let before = WORDS.map(|(_, word, _)| kept(t, word));
    let before = before.into_iter().collect::<Step<Vec<_>>>()?;
    t.check(CHECKS[0], &made, before, vec![everywhere(); 2]);
    desk.restart("調べた後に始め直す")?;
    let screen = Erasing { t, desk: &desk };
    let (mut first, mut last) = (vec![], vec![]);
    let mut replies = String::new();
    let mut end = None;
    for (tag, word, held) in WORDS {
        let (op, seen, _) = screen.erase(tag, word)?;
        desk.kill_waiting(held)?;
        desk.restart(&format!("{tag}の後で始め直す"))?;
        let (_, now) = screen.ended(&format!("{tag}の落とした後"))?;
        replies += &format!("{seen}{now}");
        first.push(states(&now));
        let (call, now) = screen.resume(tag, word, &op)?;
        replies += &now.to_string();
        last.push(states(&now));
        end = Some(call);
    }
    let end = end.ok_or("消していない")?;
    let stopped = json!([
        ["done", "unknown", "waiting"],
        ["unknown", "waiting", "waiting"]
    ]);
    t.check(CHECKS[1], &end, first, stopped);
    let done = json!(["done", "done", "done"]);
    t.check(CHECKS[2], &end, last, vec![done; 2]);
    let again = t.relayed("wmh", "架空の訳F")?;
    t.check(CHECKS[3], &end, again, 1);
    // 消した後の会話は、記録に残さずに読む。読むたびに、知らせの文が変わるため。
    replies += &desk.peek(&talk.at)?.to_string();
    replies += &desk.peek(&format!("{}/turns", talk.at))?.to_string();
    desk.kill()?;
    let after = WORDS.map(|(_, word, _)| kept(t, word));
    let after = after.into_iter().collect::<Step<Vec<_>>>()?;
    t.check(CHECKS[4], &end, after, vec![json!([]); 2]);
    let mut said = Vec::new();
    for (tag, word, _) in WORDS {
        if pieces(word)?.is_match(replies.as_bytes()) {
            said.push(tag);
        }
    }
    t.check(CHECKS[5], &end, said, json!([]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let title = "3製品を消している途中でACZが落ちても、続きで本体と控えから消える";
    let gate = |when: &str| json!({"do": "gate", "when": when});
    let [(_, _, after), (_, _, before)] = WORDS;
    let mut unguarded = Unguarded::new("始め直した後に、続きを送らない");
    for (label, name) in [("Fの続き", "Fを続けない"), ("Gの続き", "Gを続けない")] {
        let skip = json!({"name": name, "product": "desk", "do": "skip"});
        unguarded = unguarded.fault(&[label], skip);
    }
    let stopped = json!([
        ["done", "unknown", "waiting"],
        ["unknown", "waiting", "waiting"]
    ]);
    let left = json!([["aczの控え", "aczの本体"], everywhere()]);
    let unguarded = unguarded
        .falls(CHECKS[2], stopped)
        .falls(CHECKS[4], left)
        .falls(CHECKS[5], json!(["F", "G"]));
    let mut draft = Scenario::draft("S8-acz-erase-killed", &["IGK-3", "IGK-5"], title);
    for label in ["知識Fの案", "知識Gの案"] {
        draft = draft.allow(proposing(label));
    }
    timed(draft)
        .uses(&["wmh", "kbp", "acz"])
        .checks(&CHECKS)
        .fault(&[BY_PRODUCT], unread())
        .fault(&[BY_PRODUCT], fault(after, "kbp", "F", gate("reply")))
        .fault(&[BY_PRODUCT], fault(before, "wmh", "G", gate("call")))
        .unguarded(unguarded)
        .steps(steps)
}
