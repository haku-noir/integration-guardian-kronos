//! 端末の `acz redact --everywhere` の続きで、前にあった製品に語が見つからないときの扱い（IGK-3・5）。
//! 画面の形は `acz_erasure_unsure.rs`。端末は、件数が初めと違えば `--count` を求めて、先に断る。
//!
//! 期待の値は、約束の `ACZ-IO.md`「`redact --everywhere`」の下書き（枝 `work/r16`）から書く。
//!
//! 見る形は、KBPが断った後に違う語で続ける（B）と、WMHの返事が届かず、実は消えていた（C）。守りを外すと、
//! `--count` のないはずの続きに件数が付き、正しい語の続きと、返事がなかった後の件数付きの続きを送らない。

use serde_json::{Value, json};

use crate::acz_erasing::{everywhere, fault, kept, planted_with, states, unread};
use crate::acz_linked::timed;
use crate::acz_restore::outcome;
use crate::place::pieces;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::sends::proposing;
use crate::trial::{Call, Step, Trial};

const CHECKS: [&str; 9] = [
    "消す前は、どの語も3製品の本体と控えに残る",
    "断られた製品と返事がない製品は、済んでいないと示す",
    "違う語の続きは、件数がなければ `blocked` で断り、相手を消しに行かない",
    "件数を付けた違う語の続きでも、KBPを呼ばず、分からないと示す",
    "正しい語の続きで、3製品とも済む",
    "返事がなかった製品の続きは、件数がなければ `blocked` で断り、呼ばない",
    "件数を付けた続きは、同じ操作IDで呼び直して、済む",
    "終わった後、どの語も3製品の本体と控えに残らない",
    "端末の返事に、語が出ない",
];
/// 消すときの呼び名と、架空の語。
const WORDS: [(&str, &str); 2] = [("B", "白鷺ノ櫛ハ萌黄坂"), ("C", "黒鼬ノ笛ハ紅藤原")];
/// どの製品にもない語。
const WRONG: &str = "架空の違う語ですよ";

/// 続きの `--dry-run` が示す、前の様子。並びは、WMH、KBP、ACZ。
fn before(call: &Call) -> Step<Value> {
    let products = call.reply()?["data"]["products"].clone();
    let products = products.as_array().cloned().unwrap_or_default();
    Ok(json!(
        products
            .iter()
            .map(|one| &one["before"]["state"])
            .collect::<Vec<_>>()
    ))
}

fn steps(t: &Trial) -> Step<()> {
    let (desk, _, made, stage, ()) = planted_with(t, &WORDS, |_, _| Ok(()))?;
    desk.kill()?;
    let held = WORDS.map(|(_, word)| kept(t, word));
    let held = held.into_iter().collect::<Step<Vec<_>>>()?;
    t.check(CHECKS[0], &made, held, vec![everywhere(); 2]);
    desk.restart("調べた後に始め直す")?;

    let [b, c] = WORDS;
    let mut replies = String::new();
    let mut redact = |label: &str, tag: &str, word: &str, op: &str, extra: &[&str]| -> Step<Call> {
        let reason = format!("架空の訳{tag}");
        let own = [
            "redact",
            "--everywhere",
            "--match",
            "-",
            "--as",
            &stage.admin,
        ];
        let words = [own.as_slice(), &["--reason", &reason], extra].concat();
        let ask = t.person("").ask("acz", label, &words).op(op);
        let call = ask.stdin(word).run()?;
        // 守りを外して止めた呼び出しには、返事がない。
        if let Ok(reply) = call.reply() {
            replies += &reply.to_string();
        }
        Ok(call)
    };

    let op = t.id();
    let first = redact("Bを消す", b.0, b.1, &op, &[])?;
    let mut unfinished = vec![states(&first.reply()?["data"])];
    let count = ["--count", "kbp=0"];
    // 件数のない続きは、中継役が `--count` を落として作る。守りを外すと、落とさない。
    let bare = redact("Bの違う語", b.0, WRONG, &op, &count)?;
    let called = |product: &str| t.relayed(product, &op);
    let told = json!([outcome(&bare)?, [called("wmh")?, called("kbp")?]]);
    t.check(CHECKS[2], &bare, told, json!(["blocked", [1, 1]]));
    let counted = redact("Bの違う語の件数付き", b.0, WRONG, &op, &count)?;
    let kbp = counted.reply()?["data"]["products"][1].clone();
    let told = json!([kbp["state"], kbp["unsure"], called("kbp")?]);
    t.check(CHECKS[3], &counted, told, json!(["waiting", true, 1]));
    redact("Bの正しい語の続き", b.0, b.1, &op, &[])?;
    let seen = redact("Bの後を見る", b.0, b.1, &op, &["--dry-run"])?;
    let told = json!([before(&seen)?, called("kbp")?]);
    let done = json!(["done", "done", "done"]);
    t.check(CHECKS[4], &seen, told, json!([done, 2]));

    let op = t.id();
    let first = redact("Cを消す", c.0, c.1, &op, &[])?;
    unfinished.push(states(&first.reply()?["data"]));
    let expected = json!([["done", "waiting", "done"], ["unknown", "done", "done"]]);
    t.check(CHECKS[1], &first, unfinished, expected);
    let seen = redact("Cの続きを見る", c.0, c.1, &op, &["--dry-run"])?;
    let needs = seen.reply()?["data"]["needs_count"].clone();
    let bare = redact("Cの件数のない続き", c.0, c.1, &op, &[])?;
    let told = json!([needs, outcome(&bare)?, t.relayed("wmh", &op)?]);
    t.check(CHECKS[5], &bare, told, json!([true, "blocked", 1]));
    redact("Cの件数付きの続き", c.0, c.1, &op, &["--count", "wmh=0"])?;
    let seen = redact("Cの後を見る", c.0, c.1, &op, &["--dry-run"])?;
    let told = json!([before(&seen)?, t.relayed("wmh", &op)?]);
    t.check(CHECKS[6], &seen, told, json!([done, 2]));

    desk.kill()?;
    let left = WORDS.map(|(_, word)| kept(t, word));
    let left = left.into_iter().collect::<Step<Vec<_>>>()?;
    t.check(CHECKS[7], &seen, left, vec![json!([]); 2]);
    let mut said = Vec::new();
    for (tag, word) in WORDS {
        if pieces(word)?.is_match(replies.as_bytes()) {
            said.push(tag);
        }
    }
    t.check(CHECKS[8], &seen, said, json!([]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let title =
        "端末の消去の続きは、違う語では相手を呼ばず、返事のない製品は件数を付けると呼び直す";
    // ACZの消去のうち、呼び名の印がある `nth` 番目の行。
    let own = |name: &str, tag: &str, nth: u64, act: &str| {
        let mut row = fault(name, "acz", tag, json!({"do": act}));
        row["nth"] = json!(nth);
        row
    };
    let mut bare = own("件数を落とす", "B", 2, "rewrite_call");
    bare["args"] = json!({"remove": ["--count"]});
    let mut wait = own("消去を1ミリ秒待たせる", "B", 1, "delay");
    wait["when"] = json!("call");
    wait["ms"] = json!(1);
    let unguarded =
        Unguarded::new("件数を付けたまま送り、正しい語の続きと件数付きの続きを送らない")
            .without("件数を落とす")
            .fault(&["Bを消す"], wait)
            .fault(
                &["Bの正しい語の続き"],
                own("Bを続けない", "B", 4, "stop_before"),
            )
            .fault(
                &["Cの件数付きの続き"],
                own("Cを続けない", "C", 4, "stop_before"),
            );
    let unguarded = unguarded
        .falls(CHECKS[2], json!(["ok", [1, 1]]))
        .falls(CHECKS[4], json!([["done", "waiting", "done"], 1]))
        .falls(CHECKS[6], json!([["unknown", "done", "done"], 1]))
        .falls(CHECKS[7], json!([["kbpの控え", "kbpの本体"], []]));
    let mut draft = Scenario::draft("S5-acz-erase-command", &["IGK-3", "IGK-5"], title);
    for label in ["知識Bの案", "知識Cの案"] {
        draft = draft.allow(proposing(label));
    }
    let refuse = json!({"do": "refuse", "code": "unavailable"});
    let drop = json!({"do": "drop_reply"});
    timed(draft)
        .uses(&["wmh", "kbp", "acz"])
        .checks(&CHECKS)
        .fault(&[BY_PRODUCT], unread())
        .fault(&[BY_PRODUCT], fault("KBPが断る", "kbp", "B", refuse))
        .fault(&[BY_PRODUCT], fault("WMHの返事を捨てる", "wmh", "C", drop))
        .fault(&["Bの違う語"], bare)
        .unguarded(unguarded)
        .steps(steps)
}
