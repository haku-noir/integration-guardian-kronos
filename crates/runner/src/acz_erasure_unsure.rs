//! ACZの画面から3製品を消す続きで、前にあった製品に語が見つからないときの扱い（IGK-3・5）。呼んでいない
//! 製品は、消えたのか、文字列が違うのか、分からないと示して、済んだにしない。返事が届かなかった製品は、
//! 同じ操作IDで呼び直して確かめる。
//!
//! 期待の値は、約束の `ACZ-IO.md`「`redact --everywhere`」の下書き（枝 `work/r16`）から書く。
//! **ACZ `ed7d689` は、この形になっていないので、不合格になる。**
//!
//! 見る形は、断られた後に違う語で続ける（B）、返事が届かず、実は消えていた（C、E）、消した後の返事の前で
//! ACZが落ちた（F）、呼ぶ前に落ちた後に違う語で続ける（G）。守りを外すと、B の正しい語の続き、C、E、F の
//! 続き、G の後の新しい消去を送らない。

use serde_json::{Value, json};

use crate::acz_erasing::{Erasing, everywhere, fault, kept, planted, states, unread};
use crate::acz_linked::timed;
use crate::place::pieces;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::sends::proposing;
use crate::trial::{Call, Step, Trial};

const CHECKS: [&str; 9] = [
    "消す前は、どの語も3製品の本体と控えに残る",
    "返事がないか、断られた製品は、済んでいないと示す",
    "断られた製品は、違う語の続きで呼ばず、分からないと示す",
    "返事がなかった製品は、続きで同じ操作IDで呼び直して、済む",
    "違う語の後でも、正しい語の続きで3製品とも済む",
    "行われていなかった製品は、違う語の続きで呼んでも、分からないまま",
    "その後は、正しい語でも呼ばず、新しい消去を示す",
    "終わった後、どの語も3製品の本体と控えに残らない",
    "画面の返事に、語が出ない",
];
/// 消すときの呼び名と、架空の語。
const WORDS: [(&str, &str); 5] = [
    ("B", "紅梟ノ札ハ山吹峠"),
    ("C", "銀貂ノ印ハ瑠璃淵"),
    ("E", "藍狢ノ紋ハ飴色浜"),
    ("F", "朱鷺ノ環ハ鈍色崖"),
    ("G", "玄鶴ノ鈴ハ浅葱沼"),
];
/// どの製品にもない語。
const WRONG: &str = "架空の違う語ですよ";
/// ACZを落とす所の行。F はKBPが消した後、G はWMHを呼ぶ前。
const AFTER: &str = "KBPの返事で待たせる";
const BEFORE: &str = "WMHを呼ぶ前で待たせる";

/// 続きの後の、`at` 番目の製品の `[様子, unsure]` と、`op` でその製品を呼んだ回数。
fn seen(t: &Trial, now: &Value, at: usize, op: &str) -> Step<Value> {
    let (one, product) = (&now["products"][at], ["wmh", "kbp"][at]);
    let called = t.relayed(product, op)?;
    Ok(json!([one["state"], one["result"]["unsure"], called]))
}

struct Run<'a, 't> {
    screen: Erasing<'a, 't>,
    replies: String,
}

impl Run<'_, '_> {
    /// 見て消す。`held` があれば、その行で待たせたまま落とす。返すのは、操作IDと、止まった様子。
    fn erase(&mut self, tag: &str, word: &str, held: Option<&str>) -> Step<(String, Value)> {
        let (op, seen, _) = self.screen.erase(tag, word)?;
        if let Some(held) = held {
            self.screen.desk.kill_waiting(held)?;
            self.screen.desk.restart(&format!("{tag}の後で始め直す"))?;
        }
        let (_, now) = self.screen.ended(&format!("{tag}の結果"))?;
        self.replies += &format!("{seen}{now}");
        Ok((op, now))
    }

    fn resume(&mut self, name: &str, word: &str, op: &str) -> Step<(Call, Value)> {
        let (call, now) = self.screen.resume(name, word, op)?;
        self.replies += &now.to_string();
        Ok((call, now))
    }
}

fn steps(t: &Trial) -> Step<()> {
    let (desk, talk, made) = planted(t, &WORDS)?;
    desk.kill()?;
    let before = WORDS.map(|(_, word)| kept(t, word));
    let before = before.into_iter().collect::<Step<Vec<_>>>()?;
    t.check(CHECKS[0], &made, before, vec![everywhere(); 5]);
    desk.restart("調べた後に始め直す")?;
    let mut run = Run {
        screen: Erasing { t, desk: &desk },
        replies: String::new(),
    };
    let [b, c, e, f, g] = WORDS;

    let (op, now) = run.erase(b.0, b.1, None)?;
    let mut first = vec![states(&now)];
    let (at_refused, now) = run.resume("Bの違う語", WRONG, &op)?;
    let refused = seen(t, &now, 0, &op)?;
    let (_, now) = run.resume("Bの正しい語", b.1, &op)?;
    let corrected = states(&now);

    let mut again = vec![];
    for ((tag, word), at, held) in [(c, 0, None), (e, 1, None), (f, 1, Some(AFTER))] {
        let (op, now) = run.erase(tag, word, held)?;
        first.push(states(&now));
        let (_, now) = run.resume(tag, word, &op)?;
        again.push(seen(t, &now, at, &op)?);
        if tag == "F" {
            // 落とす前に済んだWMHは、呼び直さない。
            again.push(json!(t.relayed("wmh", &op)?));
        }
    }

    let (op, now) = run.erase(g.0, g.1, Some(BEFORE))?;
    first.push(states(&now));
    let (at_missed, now) = run.resume("Gの違う語", WRONG, &op)?;
    let missed = seen(t, &now, 0, &op)?;
    let (at_stopped, now) = run.resume("Gの正しい語", g.1, &op)?;
    let why = now["products"][0]["result"]["why"].as_str();
    let told = why.is_some_and(|why| why.contains("新しい消去"));
    let stopped = json!([seen(t, &now, 0, &op)?, told]);
    // G の語を、新しい消去で消す。
    run.erase("H", g.1, None)?;
    let (end, _) = run.screen.ended("Hの後")?;

    let unfinished = json!([
        ["waiting", "done", "done"],
        ["unknown", "done", "done"],
        ["done", "unknown", "done"],
        ["done", "unknown", "waiting"],
        ["unknown", "waiting", "waiting"]
    ]);
    t.check(CHECKS[1], &end, first, unfinished);
    t.check(CHECKS[2], &at_refused, refused, json!(["waiting", true, 1]));
    let done = || json!(["done", null, 2]);
    t.check(CHECKS[3], &end, again, json!([done(), done(), done(), 1]));
    t.check(CHECKS[4], &end, corrected, json!(["done", "done", "done"]));
    let unknown = json!(["unknown", true, 2]);
    t.check(CHECKS[5], &at_missed, missed, unknown.clone());
    t.check(CHECKS[6], &at_stopped, stopped, json!([unknown, true]));
    // 消した後の会話は、記録に残さずに読む。読むたびに、知らせの文が変わるため。
    let mut replies = run.replies;
    replies += &desk.peek(&talk.at)?.to_string();
    replies += &desk.peek(&format!("{}/turns", talk.at))?.to_string();
    desk.kill()?;
    let after = WORDS.map(|(_, word)| kept(t, word));
    let after = after.into_iter().collect::<Step<Vec<_>>>()?;
    t.check(CHECKS[7], &end, after, vec![json!([]); 5]);
    let mut said = Vec::new();
    for (tag, word) in WORDS {
        if pieces(word)?.is_match(replies.as_bytes()) {
            said.push(tag);
        }
    }
    t.check(CHECKS[8], &end, said, json!([]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let title = "3製品の消去の続きは、呼んでいない製品を済んだにせず、返事のない製品は呼び直す";
    let refuse = json!({"do": "refuse", "code": "unavailable"});
    let drop = || json!({"do": "drop_reply"});
    let gate = |when: &str| json!({"do": "gate", "when": when});
    let mut unguarded = Unguarded::new("断られた形と返事がない形の続きと、新しい消去を送らない");
    for (label, name) in [
        ("Bの正しい語の続き", "Bを続けない"),
        ("Cの続き", "Cを続けない"),
        ("Eの続き", "Eを続けない"),
        ("Fの続き", "Fを続けない"),
        ("Hを消す", "新しく消さない"),
    ] {
        let skip = json!({"name": name, "product": "desk", "do": "skip"});
        unguarded = unguarded.fault(&[label], skip);
    }
    let unsent = || json!(["unknown", null, 1]);
    let left = json!([
        ["wmhの控え", "wmhの本体"],
        [],
        [],
        ["aczの控え", "aczの本体"],
        ["wmhの控え", "wmhの本体"]
    ]);
    let unguarded = unguarded
        .falls(CHECKS[3], json!([unsent(), unsent(), unsent(), 1]))
        .falls(CHECKS[4], json!(["waiting", "done", "done"]))
        .falls(CHECKS[7], left)
        .falls(CHECKS[8], json!(["F"]));
    let mut draft = Scenario::draft("S5-acz-erase-unsure", &["IGK-3", "IGK-5"], title);
    for label in [
        "知識Bの案",
        "知識Cの案",
        "知識Eの案",
        "知識Fの案",
        "知識Gの案",
    ] {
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
        .fault(&[BY_PRODUCT], fault(AFTER, "kbp", "F", gate("reply")))
        .fault(&[BY_PRODUCT], fault(BEFORE, "wmh", "G", gate("call")))
        .unguarded(unguarded)
        .steps(steps)
}
