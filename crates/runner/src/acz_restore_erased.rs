//! 控えの後のTurnの秘密を消してから、その控えに戻す（IGK-1・5、約束の5章「控えから戻したとき」、
//! `ACZ-IO.md` の5章「`changes` の種類」）。戻した会話に消したTurnはもうないので、`redacted` の
//! `first_turn` は `null`。
//!
//! KBPが消したことを読むのを、戻した後にする。戻すと位置の世代が替わるので、受ける側は、今の世代の
//! 初めから `redacted` を読まないと、KBPの抜粋が消えない（5章「`resync` を受けた側」）。
//!
//! 戻した直後のACZは、WMHとKBPの値を確かめ直すまで、会話を `unavailable` と答える。KBPは、その間の抜粋を
//! 消さずに次に回し、AIには出さない（KBPの設計。約束に書くかは、まだ決まっていない）。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_erasing::kept;
use crate::acz_linked::link;
use crate::acz_restore::outcome;
use crate::adoption::DRAFT;
use crate::desk::fine;
use crate::kbp_reading::{delivering, hide_acz, patient, show_acz};
use crate::letters::{launch, turn};
use crate::plan::Unguarded;
use crate::redact::continued;
use crate::restore::shows;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::proposing;
use crate::trial::{Step, Trial};

const SECRET: &str = "鴇羽色縹鶯鼠煤竹梔子";
const CHECKS: [&str; 5] = [
    "控えの後のTurnの秘密を消した後も、その控えに戻せる",
    "続きの変化の `redacted` は、`first_turn` が `null`",
    "ACZの確かめが終わる前にAIが開いても、秘密は出ない",
    "ACZの確かめが終わった後に開くと、KBPが写した抜粋も消える",
    "秘密が、本体にも控えにも残らない",
];

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    patient(t, "")?;
    // 始め直すと、CLIは起動し直る。
    let script = [launch(1, &[turn(&[]), turn(&[])]), launch(2, &[])].concat();
    let a = desk.talk("会話", "claude", &script)?;
    let say = |text: &str| -> Step<()> {
        fine(&desk.send(text, &a, &t.id(), text)?)?;
        desk.ended(&format!("{text}の応答の終わり"), &a)?;
        Ok(())
    };
    let cli = |label: &str, words: &[&str]| t.person("").ask("acz", label, words);
    say("架空の一")?;
    // その日の初めの控えは、裏で取る。重ねると `busy` になるので、済むのを待つ。
    desk.settled("初めの控えを待つ", "/api/v1/backups", |now| {
        let mut done = list(&now["products"]).filter(|one| one["last"].is_string());
        now["last"].is_string() && done.nth(1).is_some()
    })?;
    let words = ["backup", "create", "--as", &stage.admin];
    let made = cli("控えを作る", &words).op(&t.id()).run()?;
    let backup = made.succeeded()?.reply()?["data"]["backup"]["id"].clone();
    let backup = backup.as_str().ok_or("控えの番号がない")?;
    say(&format!("架空の二。合言葉は {SECRET}"))?;
    let evidence = format!(
        "acz:thread/{}#turn=2 | 裏付け | 原文と照合 | 合言葉は {SECRET}",
        a.id()
    );
    let text = DRAFT.replace("evidence: []", &format!("evidence: [\"{evidence}\"]"));
    let made = stage.proposal("知識の案", &text)?;
    let known = stage.accepted("知識を採用する", &made)?;

    let usual = hide_acz(t)?;
    let start = cli("消す前の位置", &["changes"]).run()?.succeeded()?;
    let start = start.reply()?["data"]["position"].clone();
    let start = start.as_str().ok_or("位置がない")?.to_owned();
    let redact = ["redact", "--match", "-", "--as", &stage.admin];
    let redact = cli("消す", &redact).op(&t.id()).stdin(SECRET);
    redact.run()?;
    desk.kill()?;
    let admin = stage.admin.as_str();
    let real = ["backup", "restore", backup, "--only", "acz", "--as", admin];
    let restored = cli("戻す", &real).op(&t.id()).run()?;
    t.check(CHECKS[0], &restored, outcome(&restored)?, "ok");
    desk.restart("始め直す")?;

    // 戻せなければ、位置の世代は替わらないので、消す前の位置から読む。
    let since = continued(&restored).unwrap_or(start);
    let call = cli("続きの変化", &["changes", "--after", &since]).run()?;
    let items = call.whole()?["data"]["items"].clone();
    let whole = format!("acz:thread/{}", a.id());
    let told: Vec<Value> = list(&items)
        .filter(|item| item["type"] == "redacted")
        .map(|item| json!([item["ref"] == whole, item["first_turn"]]))
        .collect();
    t.check(CHECKS[1], &call, json!(told), json!([[true, null]]));

    show_acz(t, &usual)?;
    let words = ["open", known.as_str(), "--level", "4"];
    // 人の読みでは、KBPは変化を読まないので、AIが開く。
    let agent = t.agent("claude", &stage.lead)?;
    let early = agent.ask("kbp", "戻した直後にAIが開く", &words).run()?;
    t.check(CHECKS[2], &early, shows(&early, SECRET)?, false);
    // ACZは、次の応答の準備で確かめ直す。戻した会話は、起動後の確認待ちで止まっている。
    fine(&desk.send("戻した後の入力", &a, &t.id(), "架空の戻した後の入力")?)?;
    let release = format!("{}/release", a.at);
    let body = json!({"reason": "recovery"});
    fine(&desk.change("止めを外す", &release, &t.id(), body)?)?;
    desk.ended("戻した後の応答の終わり", &a)?;
    agent.ask("kbp", "確かめの後にAIが開く", &words).run()?;
    let opened = stage.person.ask("kbp", "戻した後の根拠", &words).run()?;
    t.check(CHECKS[3], &opened, shows(&opened, SECRET)?, false);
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
    t.check(CHECKS[4], &opened, kept(t, SECRET)?, json!([]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let row = json!({"name": "消さない", "product": "acz", "op": "redact", "do": "stop_before"});
    // 消さなければ、戻す前の内容の控えと、KBPの抜粋に、秘密が残る。
    let unguarded = Unguarded::new("消さない")
        .fault(&["消す"], row)
        .falls(CHECKS[1], json!([]))
        .falls(CHECKS[2], true)
        .falls(CHECKS[3], true)
        .falls(CHECKS[4], json!(["aczの控え", "kbpの本体"]));
    let title = "控えの後のTurnの秘密を消してから、ACZをその控えに戻す";
    delivering(Scenario::draft(
        "S8-acz-erased-after",
        &["IGK-1", "IGK-5"],
        title,
    ))
    .allow(proposing("知識の案"))
    .uses(&["wmh", "kbp", "acz"])
    .checks(&CHECKS)
    .unguarded(unguarded)
    .steps(steps)
}
