//! 応答の途中で書いた知識を、同じ応答の中で開いても、KBPとACZが待ち合わないこと（IGK-8）。ACZを控えから
//! 戻した後にも行う。
//!
//! 期待の値は、KBPの `docs/detail.md` の「ACZの会話」と「発端の引き継ぎ」、ACZの `docs/DETAIL.md` の
//! 「値の読み直し」から書く。書くときには、発端のTurnをACZに尋ねない。読むときに尋ね、応答の途中のTurnも
//! 値が決まっているので、`stale_source` は付かない。戻した直後は、ACZが読み直し終わるまで付くことがあるので、
//! 全部には付かないことまでを見る。
//!
//! 混んで打ち切られないように、KBPの待ちは長くする。守りを外すと、KBPの設定に、ないACZの場所を書く。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_linked::{actor, link};
use crate::adoption::DRAFT;
use crate::desk::{Desk, Talk, fine};
use crate::fake;
use crate::kbp_reading::{MATCH, delivering, item, patient, replied, run, status};
use crate::letters::{launch, turn};
use crate::plan::{Allowed, BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::proposing;
use crate::trial::{Call, Step, Trial};

const DONE: &str = "同じ応答の中で書き、採用の後に開き、当てられる（戻す前と後）";
const FRESH: &str = "戻す前は、書いた後の読みにstale_sourceが付かない";
const RESTORED: &str = "戻した後も、書いた後の読みの全部にはstale_sourceが付かない";

const SETTINGS: &str = "KBPの設定を置く";
const READS: [&str; 6] = [
    "show",
    "open",
    "match",
    "search",
    "投入のshow",
    "2回目のmatch",
];

/// 案を足し、採用を待って開き、投入して、もう一度読む。
fn script(name: &str) -> Vec<Value> {
    let file = |end: &str| format!("{name}{end}");
    let wait = |end: &str| json!({"do": "wait", "file": file(end)});
    let (known, entry) = (format!("<{name}-known"), format!("<{name}-entry"));
    vec![
        run(&["kbp", "proposal", "add", "--file", &file(".md")]),
        wait("-accepted"),
        run(&["kbp", "show", &known]),
        run(&["kbp", "open", &known, "--level", "1"]),
        run(&["kbp", "match", "--input", "match.json"]),
        run(&["kbp", "search", "架空の知識"]),
        run(&["kbp", "capture", "--input", &file("-capture.json")]),
        wait("-captured"),
        run(&["kbp", "show", &entry]),
        run(&["kbp", "match", "--input", "match.json"]),
    ]
}

/// 1回の応答。返すのは、読めた値と、`stale_source` の付いた読み。
fn round(
    t: &Trial,
    stage: &Stage,
    desk: &Desk,
    a: &Talk,
    name: &str,
) -> Step<(Call, Value, Value)> {
    let label = |what: &str| format!("{name}の{what}");
    fine(&desk.send(&label("依頼"), a, &t.id(), "架空の依頼")?)?;
    let proposed = format!("\"{name}.md");
    desk.ran(&label("案"), a, |done| {
        done.to_string().contains(&proposed)
    })?;
    let made = item(&replied(t, "会話", &proposed)?);
    let known = stage.accepted(&label("採用"), &made)?;
    t.plant(&format!("work/会話/{name}-known"), &known)?;
    t.plant(&format!("work/会話/{name}-accepted"), "")?;
    let file = format!("{name}-capture.json");
    desk.ran(&label("投入"), a, |done| done.to_string().contains(&file))?;
    let entry = item(&replied(t, "会話", &file)?).0;
    t.plant(&format!("work/会話/{name}-entry"), &entry)?;
    t.plant(&format!("work/会話/{name}-captured"), "")?;
    let call = desk.ended(&label("応答の終わり"), a)?;
    let done = fake::commands(t.place, "会話")?;
    let replies: Vec<&Value> = list(&done).map(|row| &row["reply"]).collect();
    let Some([_, show, open, matched, search, _, shown, again]) =
        replies.last_chunk::<8>().copied()
    else {
        return Err(format!("会話のコマンドが足りない: {done}"));
    };
    let has = |reply: &Value| reply["data"].to_string().contains(&known);
    let seen = json!([
        status(show),
        status(open),
        has(matched),
        has(search),
        status(shown)
    ]);
    let stale =
        |reply: &Value| list(&reply["warnings"]).any(|warning| warning["code"] == "stale_source");
    let reads = [show, open, matched, search, shown, again];
    let told = READS.iter().zip(reads).filter(|(_, reply)| stale(reply));
    let told: Value = told.map(|(name, _)| *name).collect();
    Ok((call, seen, told))
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    let mut told = json!({"label": SETTINGS});
    let mut lines = String::new();
    if let Some((name, _)) = t.fault(SETTINGS).filter(|(_, act)| act == "lose_acz") {
        let nowhere = json!(t.place.dir.join("noacz/acz.exe").to_string_lossy());
        lines = format!("acz = {nowhere}\n");
        told["fault"] = json!(name);
    }
    patient(t, &lines)?;
    t.tell(told)?;

    let scripts = [
        launch(1, &[turn(&script("a"))]),
        launch(2, &[turn(&script("c"))]),
        launch(3, &[turn(&script("c"))]),
    ]
    .concat();
    let a = desk.talk("会話", "claude", &scripts)?;
    actor(&desk, "Aの担当", &a)?;
    for (name, mark) in [("a", "甲"), ("c", "乙")] {
        let text = DRAFT
            .replace("title: 架空の知識", &format!("title: 架空の知識{mark}"))
            .replace("topics: [架空]", "topics: [家計]");
        t.plant(&format!("work/会話/{name}.md"), &text)?;
        let body = json!({"body": format!("架空の投入{mark} 目印")});
        t.plant(&format!("work/会話/{name}-capture.json"), &body.to_string())?;
    }
    t.plant(
        "work/会話/match.json",
        &json!({ "title": MATCH }).to_string(),
    )?;
    let (call, before, stale) = round(t, &stage, &desk, &a, "a")?;
    t.check(FRESH, &call, stale, json!([]));

    let cli = |label: &str, words: &[&str]| -> Step<Value> {
        let ask = t.person("").ask("acz", label, words);
        ask.op(&t.id()).run()?.succeeded()?.reply()
    };
    let made = cli("控えを作る", &["backup", "create", "--as", &stage.admin])?;
    let backup = made["data"]["backup"]["id"].as_str();
    let backup = backup.ok_or("控えの番号がない")?.to_owned();
    desk.kill()?;
    cli(
        "戻す",
        &[
            "backup",
            "restore",
            &backup,
            "--only",
            "acz",
            "--as",
            &stage.admin,
        ],
    )?;
    desk.restart("始め直す")?;
    let release = format!("{}/release", a.at);
    let body = json!({"reason": "recovery"});
    fine(&desk.change("確認待ちを外す", &release, &t.id(), body)?)?;
    let (call, after, stale) = round(t, &stage, &desk, &a, "c")?;
    let not_all = stale.as_array().map_or(0, Vec::len) < READS.len();
    t.check(RESTORED, &call, not_all, true);
    let done = json!(["ok", "ok", true, true, "ok"]);
    t.check(DONE, &call, json!([before, after]), json!([done, done]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let lost = json!({"name": "ACZの場所を見失わせる", "product": "desk", "do": "lose_acz"});
    let unguarded = Unguarded::new("KBPの設定に、ないACZの場所を書く")
        .fault(&[SETTINGS], lost)
        .falls(FRESH, json!(READS))
        .falls(RESTORED, false);
    let title = "応答の途中で書いた知識を同じ応答で開いても、待ち合わない。ACZを戻した後も同じ";
    let draft = Scenario::draft("S1-kbp-same-turn", &["IGK-8"], title);
    let written = Allowed {
        count: 2,
        ..proposing(BY_PRODUCT)
    };
    delivering(draft)
        .allow(written)
        .uses(&["wmh", "kbp", "acz"])
        .checks(&[FRESH, RESTORED, DONE])
        .unguarded(unguarded)
        .steps(steps)
}
