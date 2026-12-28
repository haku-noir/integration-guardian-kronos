//! 控えの後の会話やTurnに、厳しくすることと消すことをしてから、その控えにACZを戻す（IGK-1・5、約束の
//! 5章「`resync` を受けた側」と `ACZ-IO.md` の下書き、枝 `work/r16`）。渡す側のACZは、戻した中身に
//! 会話やTurnがなくても、`first_turn` が `null` の `visibility` と `redacted` を、参照だけで出す。
//!
//! **ACZ `3a814b1` は、戻して失われた会話とTurnの `visibility` と、会話ごと失われた
//! `redacted` を出さないので、不合格になる。**
//!
//! 守りを外すと、会話を厳しくせず、秘密を消さない。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_erasing::planted_with;
use crate::acz_held::{deny, value};
use crate::acz_linked::timed;
use crate::desk::{Talk, fine};
use crate::letters::{acz, turn};
use crate::plan::Unguarded;
use crate::restore::text;
use crate::scenario::Scenario;
use crate::tightened_after::since;
use crate::trial::{Call, Step, Trial};

const SECRET: &str = "架空の合言葉は海松藍";
const CHECKS: [&str; 5] = [
    "戻す前は、厳しくした会話は1番から、それを読んだ会話は2番から `visibility` が出る",
    "会話ごと控えにないと、`first_turn` が `null` の `visibility` が、参照だけで出る",
    "厳しくしたTurnだけが控えにないと、`first_turn` が `null` の `visibility` が、参照だけで出る",
    "会話ごと控えにないと、`first_turn` が `null` の `redacted` が、参照だけで出る",
    "戻した後、控えの後の会話とTurnはなく、控えの前のTurnはある",
];

/// 変化のうち、`on` の `kind` の件の、`fields` の値。
fn rows(call: &Call, kind: &str, on: &str, fields: &[&str]) -> Step<Value> {
    let items = call.whole()?["data"]["items"].clone();
    let mine = list(&items).filter(|item| item["type"] == kind && item["ref"] == on);
    let each = |item: &Value| fields.iter().map(|field| item[*field].clone()).collect();
    Ok(Value::Array(mine.map(each).collect::<Vec<Value>>()))
}

fn steps(t: &Trial) -> Step<()> {
    let say = |desk: &crate::desk::Desk, label: &str, to: &Talk, text: &str| -> Step<()> {
        fine(&desk.send(label, to, &t.id(), text)?)?;
        desk.ended(&format!("{label}の応答の終わり"), to)?;
        Ok(())
    };
    // cは控えの前に作り、控えの後の2番で、aを読む。
    let (desk, _, made, stage, c) = planted_with(t, &[], |_, desk| {
        let read = acz(&["thread", "read", "<ref-a"]);
        let script = [turn(&[]), turn(&[read]), turn(&[])].concat();
        let c = desk.talk("c", "claude", &script)?;
        say(desk, "cの控えの前の入力", &c, "架空の控えの前の入力")?;
        Ok(c)
    })?;
    let backup = text(&made.reply()?["data"]["backup"]["id"])?;
    let admin = stage.admin.as_str();
    let cli = |label: &str, words: &[&str]| t.person("").ask("acz", label, words);
    let talk = |folder: &str| desk.talk(folder, "claude", &[turn(&[]), turn(&[])].concat());
    let [a, e] = [talk("a")?, talk("e")?];
    let [of_a, of_c, of_e] = [&a, &c, &e].map(|talk| format!("acz:thread/{}", talk.id()));
    say(&desk, "aの入力", &a, "架空の読ませる話")?;
    t.plant("work/c/ref-a", &of_a)?;
    say(&desk, "cの控えの後の入力", &c, "架空の控えの後の入力")?;
    say(&desk, "eの入力", &e, SECRET)?;
    let words = ["redact", "--match", "-", "--as", admin];
    let redact = cli("消す", &words).op(&t.id()).stdin(SECRET);
    redact.run()?;
    value(t, &desk, "会話を厳しくする", &a, deny())?;

    let call = cli("戻す前の位置", &["changes"]).run()?;
    let generation = text(&call.succeeded()?.reply()?["data"]["position"])?;
    let generation = generation.split(':').next().unwrap_or_default();
    let first = format!("{generation}:0");
    let words = ["changes", "--type", "visibility", "--after", &first];
    let call = cli("戻す前の変化", &words).run()?;
    let turns = |on: &str| rows(&call, "visibility", on, &["first_turn"]);
    let found = json!([turns(&of_a)?, turns(&of_c)?]);
    t.check(CHECKS[0], &call, found, json!([[[1]], [[2]]]));
    desk.kill()?;

    let real = ["backup", "restore", &backup, "--only", "acz", "--as", admin];
    let restored = cli("ACZを戻す", &real).op(&t.id()).run()?;
    let after = since(&restored.succeeded()?)?;
    desk.restart("始め直す")?;
    let only = ["first_turn", "source"];
    let words = ["changes", "--type", "visibility", "--after", &after];
    let call = cli("続きのvisibility", &words).run()?;
    for (check, on) in [(CHECKS[1], &of_a), (CHECKS[2], &of_c)] {
        let found = rows(&call, "visibility", on, &only)?;
        t.check(check, &call, found, json!([[null, null]]));
    }
    let words = ["changes", "--type", "redacted", "--after", &after];
    let call = cli("続きのredacted", &words).run()?;
    let found = rows(&call, "redacted", &of_e, &only)?;
    t.check(CHECKS[3], &call, found, json!([[null, null]]));
    let [second, first] = [2, 1].map(|turn| format!("{of_c}#turn={turn}"));
    let mut calls = Vec::new();
    for (label, on) in [
        ("aを開く", &of_a),
        ("eを開く", &of_e),
        ("cの2番を開く", &second),
        ("cの1番を開く", &first),
    ] {
        calls.push(cli(label, &["resolve", on]).run()?);
    }
    let status = |call: &Call| Ok(call.reply()?["data"]["items"][0]["status"].clone());
    let found: Step<Vec<Value>> = calls.iter().map(status).collect();
    let expected = json!(["not_found", "not_found", "lost", "ok"]);
    t.check(CHECKS[4], &calls[3], json!(found?), expected);
    Ok(())
}

pub fn scenario() -> Scenario {
    let open = json!({"name": "会話を閉じない", "product": "desk", "do": "loosen"});
    let keep = json!({"name": "消さない", "product": "acz", "op": "redact", "do": "stop_before"});
    let unguarded = Unguarded::new("会話を厳しくせず、秘密を消さない")
        .fault(&["会話を厳しくする"], open)
        .fault(&["消す"], keep)
        .falls(CHECKS[0], json!([[], []]))
        .falls(CHECKS[1], json!([]))
        .falls(CHECKS[2], json!([]))
        .falls(CHECKS[3], json!([]));
    let title = "控えにない会話とTurnの、厳しくしたことと消したことが、参照だけで伝わる";
    let draft = Scenario::draft("S8-acz-gone-after", &["IGK-1", "IGK-5"], title);
    timed(draft)
        .uses(&["wmh", "kbp", "acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(steps)
}
