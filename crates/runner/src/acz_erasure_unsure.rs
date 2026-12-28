//! ACZの画面から3製品を消す続きで、前にあった製品に語が見つからなければ、その製品を呼ばず、分からないと
//! 示して、済んだにしないこと（IGK-3・5）。消えたのか、文字列が違うのか、分からないため。
//!
//! 期待の値は、約束の `ACZ-IO.md`「`redact --everywhere`」の下書き（枝 `work/r16`）から書く。
//! **ACZ `ed7d689` は、この形になっていないので、不合格になる。**
//!
//! 見る形は、違う語で続ける（B）、返事が届かず、実は消えていた（C、E）、消した後の返事の前でACZが落ちた
//! （F）。守りを外すと、B の正しい語の続きと、C、E、F の続きを送らない。

use serde_json::{Value, json};

use crate::acz_erasing::{Erasing, everywhere, fault, kept, planted, states, unread};
use crate::acz_linked::timed;
use crate::place::pieces;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::sends::proposing;
use crate::trial::{Step, Trial};

const CHECKS: [&str; 7] = [
    "消す前は、どの語も3製品の本体と控えに残る",
    "返事がないか、断られた製品は、済んでいないと示す",
    "続きで見つからない製品は、分からないと示して、済んだにしない",
    "続きで見つからない製品は、呼ばない",
    "違う語の後でも、正しい語の続きで3製品とも済む",
    "終わった後、どの語も3製品の本体と控えに残らない",
    "画面の返事に、語が出ない",
];
/// 消すときの呼び名と、架空の語。
const WORDS: [(&str, &str); 4] = [
    ("B", "紅梟ノ札ハ山吹峠"),
    ("C", "銀貂ノ印ハ瑠璃淵"),
    ("E", "藍狢ノ紋ハ飴色浜"),
    ("F", "朱鷺ノ環ハ鈍色崖"),
];
/// どの製品にもない語。
const WRONG: &str = "架空の違う語ですよ";
/// ACZを落とす所の行。
const HELD: &str = "KBPの返事で待たせる";

fn steps(t: &Trial) -> Step<()> {
    let (desk, talk, made) = planted(t, &WORDS)?;
    desk.kill()?;
    let before = WORDS.map(|(_, word)| kept(t, word));
    let before = before.into_iter().collect::<Step<Vec<_>>>()?;
    t.check(CHECKS[0], &made, before, vec![everywhere(); 4]);
    desk.restart("調べた後に始め直す")?;
    let screen = Erasing { t, desk: &desk };
    let (mut first, mut lost, mut called) = (vec![], vec![], vec![]);
    let mut corrected = Value::Null;
    let mut replies = String::new();
    let mut end = None;
    for (tag, word) in WORDS {
        let (op, seen, _) = screen.erase(tag, word)?;
        if tag == "F" {
            desk.kill_waiting(HELD)?;
            desk.restart("Fの後で始め直す")?;
        }
        let (_, now) = screen.ended(&format!("{tag}の結果"))?;
        replies += &format!("{seen}{now}");
        first.push(states(&now));
        // 見つからなくなる製品の、呼び名と並びの番号。
        let (product, at) = match tag {
            "B" | "C" => ("wmh", 0),
            _ => ("kbp", 1),
        };
        let (name, said) = match tag {
            "B" => ("Bの違う語", WRONG),
            _ => (tag, word),
        };
        let (mut call, mut now) = screen.resume(name, said, &op)?;
        replies += &now.to_string();
        let one = &now["products"][at];
        lost.push(json!([one["state"], one["result"]["unsure"]]));
        let reason = format!("架空の訳{tag}");
        called.push(t.relayed(product, &reason)?);
        if tag == "F" {
            // 落とす前に済んだWMHも、呼び直さない。
            called.push(t.relayed("wmh", &reason)?);
        }
        if tag == "B" {
            (call, now) = screen.resume("Bの正しい語", word, &op)?;
            replies += &now.to_string();
            corrected = states(&now);
        }
        end = Some(call);
    }
    let end = end.ok_or("消していない")?;
    let unfinished = json!([
        ["waiting", "done", "done"],
        ["unknown", "done", "done"],
        ["done", "unknown", "done"],
        ["done", "unknown", "waiting"]
    ]);
    t.check(CHECKS[1], &end, first, unfinished);
    let unsure = json!([
        ["waiting", true],
        ["unknown", true],
        ["unknown", true],
        ["unknown", true]
    ]);
    t.check(CHECKS[2], &end, lost, unsure);
    t.check(CHECKS[3], &end, called, json!([1, 1, 1, 1, 1]));
    t.check(CHECKS[4], &end, corrected, json!(["done", "done", "done"]));
    // 消した後の会話は、記録に残さずに読む。読むたびに、知らせの文が変わるため。
    replies += &desk.peek(&talk.at)?.to_string();
    replies += &desk.peek(&format!("{}/turns", talk.at))?.to_string();
    desk.kill()?;
    let after = WORDS.map(|(_, word)| kept(t, word));
    let after = after.into_iter().collect::<Step<Vec<_>>>()?;
    t.check(CHECKS[5], &end, after, vec![json!([]); 4]);
    let mut said = Vec::new();
    for (tag, word) in WORDS {
        if pieces(word)?.is_match(replies.as_bytes()) {
            said.push(tag);
        }
    }
    t.check(CHECKS[6], &end, said, json!([]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let title = "3製品の消去の続きで見つからない製品は、呼ばず、済んだにしない";
    let refuse = json!({"do": "refuse", "code": "unavailable"});
    let drop = || json!({"do": "drop_reply"});
    let gate = json!({"do": "gate", "when": "reply"});
    let mut unguarded = Unguarded::new("返事が届かなかった形と、違う語の後に、続きを送らない");
    for (label, name) in [
        ("Bの正しい語の続き", "Bを続けない"),
        ("Cの続き", "Cを続けない"),
        ("Eの続き", "Eを続けない"),
        ("Fの続き", "Fを続けない"),
    ] {
        let skip = json!({"name": name, "product": "desk", "do": "skip"});
        unguarded = unguarded.fault(&[label], skip);
    }
    let lost = json!([
        ["waiting", true],
        ["unknown", null],
        ["unknown", null],
        ["unknown", null]
    ]);
    let left = json!([
        ["wmhの控え", "wmhの本体"],
        [],
        [],
        ["aczの控え", "aczの本体"]
    ]);
    let unguarded = unguarded
        .falls(CHECKS[2], lost)
        .falls(CHECKS[4], json!(["waiting", "done", "done"]))
        .falls(CHECKS[5], left)
        .falls(CHECKS[6], json!(["F"]));
    let mut draft = Scenario::draft("S5-acz-erase-unsure", &["IGK-3", "IGK-5"], title);
    for label in ["知識Bの案", "知識Cの案", "知識Eの案", "知識Fの案"] {
        draft = draft.allow(proposing(label));
    }
    timed(draft)
        .uses(&["wmh", "kbp", "acz"])
        .checks(&CHECKS)
        .fault(&[BY_PRODUCT], unread())
        .fault(&[BY_PRODUCT], fault("WMHが断る", "wmh", "B", refuse))
        .fault(
            &[BY_PRODUCT],
            fault("WMHの返事を捨てる", "wmh", "C", drop()),
        )
        .fault(
            &[BY_PRODUCT],
            fault("KBPの返事を捨てる", "kbp", "E", drop()),
        )
        .fault(&[BY_PRODUCT], fault(HELD, "kbp", "F", gate))
        .unguarded(unguarded)
        .steps(steps)
}
