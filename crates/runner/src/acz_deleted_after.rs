//! 秘密を消してから、その会話を削除して、前の控えにACZを戻す（IGK-1・5、約束の5章「`resync` を受けた側」と
//! `ACZ-IO.md` の下書き、枝 `work/r16`）。戻した後の変化に `redacted` が出て、KBPの抜粋は消える。
//! 開くと値の付いた `lost` でも、その値が「送ってよい」でも、消すのは同じ。
//!
//! 会話は3つ。甲は控えの前の会話で、秘密も控えの前。`first_turn` は、戻した会話にそのTurnがあるので1。
//! 乙は控えの後に作った会話。丙は控えの前の会話で、秘密は控えの後のTurn。乙と丙の `first_turn` は `null`。
//!
//! **ACZ `3a814b1` は、3つとも `redacted` を出さないので、不合格になる。**
//!
//! 守りを外すと、秘密を消さない。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_erasing::{kept, planted_with};
use crate::adoption::DRAFT;
use crate::desk::{Desk, Talk, fine};
use crate::kbp_reading::{delivering, hide_acz, patient, show_acz};
use crate::letters::turn;
use crate::plan::Unguarded;
use crate::restore::{shows, text};
use crate::scenario::Scenario;
use crate::sends::proposing;
use crate::tightened_after::since;
use crate::trial::{Step, Trial};

const NAMES: [&str; 3] = ["甲", "乙", "丙"];
/// 残った所は3文字の並びで探すので、ほかの文に出ない字だけにする。
const SECRETS: [&str; 3] = [
    "苅安麹塵秘色柑子",
    "鶸萌黄梔鴨跖媚茶",
    "蘇芳鈍緋璃寛鉄御納戸",
];
const CHECKS: [&str; 5] = [
    "戻した後、甲は「送ってよい」値の付いた `lost`、乙は `not_found`、丙は `lost`",
    "続きの変化に、3つの会話の `redacted` が出る",
    "ACZの確かめが終わる前にAIが開いても、秘密は出ない",
    "ACZの確かめが終わった後に開くと、KBPが写した抜粋も消える",
    "秘密が、本体にも控えにも残らない",
];

fn steps(t: &Trial) -> Step<()> {
    let say = |desk: &Desk, label: &str, to: &Talk, text: &str| -> Step<()> {
        fine(&desk.send(label, to, &t.id(), text)?)?;
        desk.ended(&format!("{label}の応答の終わり"), to)?;
        Ok(())
    };
    let written = |secret: &str| format!("架空の入力。合言葉は {secret}");
    let script = [turn(&[]), turn(&[]), turn(&[])].concat();
    let talk = |desk: &Desk, folder: &str| desk.talk(folder, "claude", &script);
    let (desk, _, made, stage, [a, c]) = planted_with(t, &[], |_, desk| {
        patient(t, "")?;
        let [a, c] = [talk(desk, "a")?, talk(desk, "c")?];
        say(desk, "甲の控えの前の入力", &a, &written(SECRETS[0]))?;
        say(desk, "丙の控えの前の入力", &c, "架空の控えの前の入力")?;
        Ok([a, c])
    })?;
    let backup = text(&made.reply()?["data"]["backup"]["id"])?;
    let admin = stage.admin.as_str();
    let cli = |label: &str, words: &[&str]| t.person("").ask("acz", label, words);
    let b = talk(&desk, "b")?;
    say(&desk, "乙の控えの後の入力", &b, &written(SECRETS[1]))?;
    say(&desk, "丙の控えの後の入力", &c, &written(SECRETS[2]))?;
    let talks = [(&a, 1), (&b, 1), (&c, 2)];
    let mut known = Vec::new();
    for (((from, no), secret), name) in talks.iter().zip(SECRETS).zip(NAMES) {
        let evidence = format!(
            "acz:thread/{}#turn={no} | 裏付け | 原文と照合 | 合言葉は {secret}",
            from.id()
        );
        let text = DRAFT
            .replace("title: 架空の知識", &format!("title: 架空の知識{name}"))
            .replace("evidence: []", &format!("evidence: [\"{evidence}\"]"));
        let made = stage.proposal(&format!("知識{name}の案"), &text)?;
        known.push(stage.accepted(&format!("知識{name}を採用する"), &made)?);
    }

    // KBPがACZの変化を読むのは、戻した後にする。
    let usual = hide_acz(t)?;
    for (secret, name) in SECRETS.iter().zip(NAMES) {
        let words = ["redact", "--match", "-", "--as", admin];
        let ask = cli(&format!("{name}の秘密を消す"), &words);
        ask.op(&t.id()).stdin(secret).run()?;
    }
    for ((from, _), name) in talks.iter().zip(NAMES) {
        let path = format!("{}/erase", from.at);
        let call = desk.until(
            &format!("{name}の会話を消す前に見る"),
            &path,
            |now| {
                let mut products = list(&now["wrote"]).peekable();
                products.peek().is_some() && products.all(|one| one["state"] == "read")
            },
        )?;
        let body = json!({"seen": call.reply()?["seen"], "accept": []});
        fine(&desk.change(&format!("{name}の会話を消す"), &path, &t.id(), body)?)?;
    }
    desk.kill()?;
    let real = ["backup", "restore", &backup, "--only", "acz", "--as", admin];
    let restored = cli("ACZを戻す", &real).op(&t.id()).run()?;
    let after = since(&restored.succeeded()?)?;
    desk.restart("始め直す")?;
    show_acz(t, &usual)?;

    let [of_a, of_b, of_c] = [&a, &b, &c].map(|talk| format!("acz:thread/{}", talk.id()));
    let words = ["changes", "--type", "redacted", "--after", &after];
    let changes = cli("続きのredacted", &words).run()?;
    let items = changes.whole()?["data"]["items"].clone();
    let rows = [&of_a, &of_b, &of_c].map(|on| {
        let mine = list(&items).filter(|item| item["ref"] == *on);
        Value::Array(mine.map(|item| item["first_turn"].clone()).collect())
    });
    let mut statuses = Vec::new();
    let mut last = None;
    for (on, name) in [&of_a, &of_b, &of_c].into_iter().zip(NAMES) {
        let call = cli(&format!("{name}の会話の参照"), &["resolve", on]).run()?;
        let item = call.reply()?["data"]["items"][0].clone();
        statuses.push(json!([item["status"], item["ai"]]));
        last = Some(call);
    }
    let last = last.ok_or("呼び出しがない")?;
    let allowed = json!({"all": "allow", "except": {}});
    let expected = json!([["lost", allowed], ["not_found", null], ["lost", null]]);
    t.check(CHECKS[0], &last, json!(statuses), expected);
    t.check(
        CHECKS[1],
        &changes,
        json!(rows),
        json!([[1], [null], [null]]),
    );

    let agent = t.agent("claude", &stage.lead)?;
    let open = |who: &str, label: String, on: &str| {
        let words = ["open", on, "--level", "4"];
        match who {
            "ai" => agent.ask("kbp", &label, &words).run(),
            _ => stage.person.ask("kbp", &label, &words).run(),
        }
    };
    let mut early = Vec::new();
    let mut last = None;
    for ((on, secret), name) in known.iter().zip(SECRETS).zip(NAMES) {
        let call = open("ai", format!("戻した直後にAIが{name}を開く"), on)?;
        early.push(shows(&call, secret)?);
        last = Some(call);
    }
    let last = last.ok_or("呼び出しがない")?;
    t.check(CHECKS[2], &last, json!(early), json!([false, false, false]));
    // ACZは、次の応答の準備で、WMHとKBPの値を確かめ直す。
    let e = talk(&desk, "e")?;
    say(&desk, "戻した後の入力", &e, "架空の戻した後の入力")?;
    let mut later = Vec::new();
    let mut last = None;
    for ((on, secret), name) in known.iter().zip(SECRETS).zip(NAMES) {
        // 人の読みでは、KBPは変化を読まないので、先にAIが開く。
        open("ai", format!("確かめの後にAIが{name}を開く"), on)?;
        let call = open("人", format!("確かめの後に人が{name}を開く"), on)?;
        later.push(shows(&call, secret)?);
        last = Some(call);
    }
    let last = last.ok_or("呼び出しがない")?;
    t.check(CHECKS[3], &last, json!(later), json!([false, false, false]));
    // 読む操作で消した抜粋は、空き領域を次の変更の操作が片付ける（KBPの `docs/detail.md` の「消去」）。
    let next = stage
        .person
        .ask("kbp", "次の変更", &["capture"])
        .op(&t.id());
    next.input(json!({"body": "架空の次の投入"}))
        .run()?
        .succeeded()?;
    // ファイルは、サーバーを止めてから読む。
    desk.kill()?;
    let left: Step<Vec<Value>> = SECRETS.iter().map(|secret| kept(t, secret)).collect();
    t.check(CHECKS[4], &last, json!(left?), json!([[], [], []]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let mut unguarded = Unguarded::new("秘密を消さない");
    for label in ["甲の秘密を消す", "乙の秘密を消す", "丙の秘密を消す"] {
        let row = json!({"name": format!("{label}をやめる"), "product": "acz", "op": "redact",
                         "do": "stop_before"});
        unguarded = unguarded.fault(&[label], row);
    }
    let unguarded = unguarded
        .falls(CHECKS[1], json!([[], [], []]))
        .falls(CHECKS[2], json!([true, true, true]))
        .falls(CHECKS[3], json!([true, true, true]))
        .falls(
            CHECKS[4],
            json!([["aczの控え", "kbpの本体"], ["kbpの本体"], ["kbpの本体"]]),
        );
    let title = "秘密を消してから会話を削除し、ACZを戻しても、KBPの抜粋が消える";
    let mut draft = Scenario::draft("S8-acz-deleted-after", &["IGK-1", "IGK-5"], title);
    for label in ["知識甲の案", "知識乙の案", "知識丙の案"] {
        draft = draft.allow(proposing(label));
    }
    delivering(draft)
        .uses(&["wmh", "kbp", "acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(steps)
}
