//! ACZの画面から、一つの語を3製品まとめて消すと、返事が届かないときや断られたときも、利用者の続きで、
//! 3製品の本体と控えから消えること（IGK-3・5、約束の3章の `redact` の呼び直し）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の11章「3製品から消す」と、`crates/server/README.md` の「消去」から書く。
//!
//! 守りを外すと、続きを送らず、KBPの返事から、届かない所を消す。

use serde_json::json;

use crate::actor::list;
use crate::acz_erasing::{Erasing, PATH, everywhere, fault, kept, kinds, planted, states};
use crate::acz_linked::timed;
use crate::desk::fine;
use crate::place::pieces;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::sends::proposing;
use crate::trial::{Step, Trial};

const CHECKS: [&str; 8] = [
    "消す前は、どの語も3製品の本体と控えに残る",
    "見ると、3製品に当たり、届かない所が出る",
    "返事がないか、断られた製品は、済んでいないと示す",
    "続きの後は、どの消去も3製品とも済む",
    "済んだ製品は、送り直しや続きで呼び直さない",
    "KBPの届かない所は、消した後も残る",
    "終わった後、どの語も3製品の本体と控えに残らない",
    "画面の返事に、語が出ない",
];
/// 消すときの呼び名と、架空の語。順に、失敗なし、WMHの返事が届かない、KBPが2回断る、KBPの返事が届かない。
const WORDS: [(&str, &str); 4] = [
    ("A", "翠鯱ノ符ハ群青泉"),
    ("C", "銀貂ノ印ハ瑠璃淵"),
    ("D", "墨鵯ノ牌ハ萌黄丘"),
    ("E", "藍狢ノ紋ハ飴色浜"),
];

fn steps(t: &Trial) -> Step<()> {
    let (desk, talk, made) = planted(t, &WORDS)?;
    desk.kill()?;
    let before = WORDS.map(|(_, word)| kept(t, word));
    let before = before.into_iter().collect::<Step<Vec<_>>>()?;
    t.check(CHECKS[0], &made, before, vec![everywhere(); 4]);
    desk.restart("調べた後に始め直す")?;
    desk.call("消す前の一覧", "GET", PATH, None)?;
    let screen = Erasing { t, desk: &desk };
    let (mut first, mut last, mut outside, mut again) = (vec![], vec![], vec![], vec![]);
    let mut replies = String::new();
    let mut end = None;
    for (tag, word) in WORDS {
        let (op, seen, body) = screen.erase(tag, word)?;
        let (mut call, mut now) = screen.ended(&format!("{tag}の結果"))?;
        replies += &format!("{seen}{now}");
        let reason = format!("架空の訳{tag}");
        if tag == "A" {
            let counts = list(&seen["products"]).map(|one| &one["count"]);
            let told = json!([
                counts.collect::<Vec<_>>(),
                kinds(&seen["products"][1]["outside"]),
                kinds(&seen["products"][2]["outside"])
            ]);
            let expected = json!([[1, 2, 2], ["source"], ["provider_history"]]);
            t.check(CHECKS[1], &call, told, expected);
            fine(&desk.change("Aを送り直す", PATH, &op, body)?)?;
            (call, now) = screen.ended("Aを送り直した後")?;
            again.push(json!([
                t.relayed("wmh", &reason)?,
                t.relayed("kbp", &reason)?
            ]));
        } else {
            first.push(states(&now));
        }
        // KBPが2回断る形は、続きも2回要る。
        let rounds = match tag {
            "A" => 0,
            "D" => 2,
            _ => 1,
        };
        for round in 1..=rounds {
            (call, now) = screen.resume(&format!("{tag}の{round}回目"), word, &op)?;
            replies += &now.to_string();
        }
        if tag != "A" {
            let done = if tag == "C" { "kbp" } else { "wmh" };
            again.push(json!(t.relayed(done, &reason)?));
        }
        last.push(states(&now));
        outside.push(kinds(&now["products"][1]["result"]["outside"]));
        end = Some(call);
    }
    let end = end.ok_or("消していない")?;
    let done = || json!(["done", "done", "done"]);
    let unfinished = json!([
        ["unknown", "done", "done"],
        ["done", "waiting", "done"],
        ["done", "unknown", "done"]
    ]);
    t.check(CHECKS[2], &end, first, unfinished);
    t.check(CHECKS[3], &end, last, vec![done(); 4]);
    t.check(CHECKS[4], &end, again, json!([[1, 1], 1, 1, 1]));
    t.check(CHECKS[5], &end, outside, vec![json!(["source"]); 4]);
    // 消した後の会話は、記録に残さずに読む。読むたびに、知らせの文が変わるため。
    replies += &desk.peek(&talk.at)?.to_string();
    replies += &desk.peek(&format!("{}/turns", talk.at))?.to_string();
    desk.kill()?;
    let after = WORDS.map(|(_, word)| kept(t, word));
    let after = after.into_iter().collect::<Step<Vec<_>>>()?;
    t.check(CHECKS[6], &end, after, vec![json!([]); 4]);
    let mut said = Vec::new();
    for (tag, word) in WORDS {
        if pieces(word)?.is_match(replies.as_bytes()) {
            said.push(tag);
        }
    }
    t.check(CHECKS[7], &end, said, json!([]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let title = "3製品の消去は、返事が届かなくても断られても、続きで本体と控えから消える";
    // ACZがKBPの「消した」を先に読むと、自分の `redact` の前に引き渡した分が消えて、件数の照合で断ることがある。
    // いつも画面の消去がACZに届くように、ACZにはKBPの変化を読ませない。
    let unread = json!({"name": "KBPの変化を読ませない", "product": "kbp", "op": "changes",
        "contains": "--after", "do": "refuse", "code": "unavailable", "times": "all"});
    let drop = || json!({"do": "drop_reply"});
    let refuse = |times: u64| json!({"do": "refuse", "code": "unavailable", "times": times});
    let unseen = json!({"name": "届かない所を消す", "product": "kbp", "op": "redact",
        "do": "rewrite_reply", "times": "all", "set": {"$.data.outside": []}});
    let mut unguarded = Unguarded::new("続きを送らず、KBPの返事から、届かない所を消す")
        .without("KBPを2回断る")
        .fault(&[BY_PRODUCT], fault("KBPを1回断る", "kbp", "D", refuse(1)))
        .fault(&[BY_PRODUCT], unseen);
    // 守りを外す前の比べ方に、中継役を通る呼び出しと、画面の口の呼び出しが、1つずつ要る。どちらも、
    // 結果を変えない。
    let wait = json!({"name": "控えを1ミリ秒待たせる", "product": "acz", "op": "backup create",
        "do": "delay", "when": "call", "ms": 1});
    let list = json!({"name": "一覧を見ない", "product": "desk", "do": "skip"});
    unguarded = unguarded
        .fault(&["控えを取る"], wait)
        .fault(&["消す前の一覧"], list);
    for (label, name) in [
        ("Cの1回目の続き", "Cを続けない"),
        ("Dの1回目の続き", "Dを続けない"),
        ("Dの2回目の続き", "Dを2回目も続けない"),
        ("Eの1回目の続き", "Eを続けない"),
    ] {
        let skip = json!({"name": name, "product": "desk", "do": "skip"});
        unguarded = unguarded.fault(&[label], skip);
    }
    let left = json!([[], [], ["kbpの控え", "kbpの本体"], []]);
    let unfinished = json!([
        ["done", "done", "done"],
        ["unknown", "done", "done"],
        ["done", "waiting", "done"],
        ["done", "unknown", "done"]
    ]);
    let unguarded = unguarded
        .falls(CHECKS[1], json!([[1, 2, 2], [], ["provider_history"]]))
        .falls(CHECKS[3], unfinished)
        .falls(CHECKS[5], json!([[], [], [], []]))
        .falls(CHECKS[6], left);
    let mut draft = Scenario::draft("S5-acz-erase", &["IGK-3", "IGK-5"], title);
    for label in ["知識Aの案", "知識Cの案", "知識Dの案", "知識Eの案"] {
        draft = draft.allow(proposing(label));
    }
    timed(draft)
        .uses(&["wmh", "kbp", "acz"])
        .checks(&CHECKS)
        .fault(&[BY_PRODUCT], unread)
        .fault(
            &[BY_PRODUCT],
            fault("WMHの返事を捨てる", "wmh", "C", drop()),
        )
        .fault(&[BY_PRODUCT], fault("KBPを2回断る", "kbp", "D", refuse(2)))
        .fault(
            &[BY_PRODUCT],
            fault("KBPの返事を捨てる", "kbp", "E", drop()),
        )
        .unguarded(unguarded)
        .steps(steps)
}
