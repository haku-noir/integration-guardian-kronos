//! ACZが3製品を消している途中で落ちても、始め直した後に、済んだ、分からない、まだ、を言い分け、利用者の
//! 続きで本体と控えから消えること（IGK-3・5）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の11章「3製品から消す」から書く。落とす前に `unknown` と書くので、
//! 呼びかけた製品は分からず、まだ呼んでいない製品は `waiting` になる。自動では続けない。ここは、呼ぶ前に
//! 落として、続きで見つかる形。製品が消した後で落とす形は `acz_erasure_unsure`。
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

const CHECKS: [&str; 5] = [
    "消す前は、語が3製品の本体と控えに残る",
    "始め直した後は、分からない、まだ、を言い分ける",
    "続きの後は、3製品とも済む",
    "終わった後、語が3製品の本体と控えに残らない",
    "画面の返事に、語が出ない",
];
/// 架空の語と、落とす所の行。
const WORD: &str = "玄鶴ノ鈴ハ浅葱沼";
const HELD: &str = "WMHを呼ぶ前で待たせる";

fn steps(t: &Trial) -> Step<()> {
    let (desk, talk, made) = planted(t, &[("G", WORD)])?;
    desk.kill()?;
    t.check(CHECKS[0], &made, kept(t, WORD)?, everywhere());
    desk.restart("調べた後に始め直す")?;
    let screen = Erasing { t, desk: &desk };
    let (op, seen, _) = screen.erase("G", WORD)?;
    desk.kill_waiting(HELD)?;
    desk.restart("Gの後で始め直す")?;
    let (_, stopped) = screen.ended("Gの落とした後")?;
    let (end, now) = screen.resume("G", WORD, &op)?;
    let mut replies = format!("{seen}{stopped}{now}");
    let expected = json!(["unknown", "waiting", "waiting"]);
    t.check(CHECKS[1], &end, states(&stopped), expected);
    t.check(
        CHECKS[2],
        &end,
        states(&now),
        json!(["done", "done", "done"]),
    );
    // 消した後の会話は、記録に残さずに読む。読むたびに、知らせの文が変わるため。
    replies += &desk.peek(&talk.at)?.to_string();
    replies += &desk.peek(&format!("{}/turns", talk.at))?.to_string();
    desk.kill()?;
    t.check(CHECKS[3], &end, kept(t, WORD)?, json!([]));
    let said = pieces(WORD)?.is_match(replies.as_bytes());
    t.check(CHECKS[4], &end, said, false);
    Ok(())
}

pub fn scenario() -> Scenario {
    let title = "3製品を消している途中でACZが落ちても、続きで本体と控えから消える";
    let gate = json!({"do": "gate", "when": "call"});
    let skip = json!({"name": "続けない", "product": "desk", "do": "skip"});
    let unguarded = Unguarded::new("始め直した後に、続きを送らない")
        .fault(&["Gの続き"], skip)
        .falls(CHECKS[2], json!(["unknown", "waiting", "waiting"]))
        .falls(CHECKS[3], everywhere())
        .falls(CHECKS[4], true);
    let draft = Scenario::draft("S8-acz-erase-killed", &["IGK-3", "IGK-5"], title);
    timed(draft.allow(proposing("知識Gの案")))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&CHECKS)
        .fault(&[BY_PRODUCT], unread())
        .fault(&[BY_PRODUCT], fault(HELD, "wmh", "G", gate))
        .unguarded(unguarded)
        .steps(steps)
}
