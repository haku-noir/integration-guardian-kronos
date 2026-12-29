//! ACZだけ、KBPだけを控えから戻しても、`codex` に送れなくしたものが緩まないこと（IGK-5・8、約束の5章
//! 「控えから戻したとき」）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の11章（控えの後に厳しくした値は当て直す）と、KBPの `docs/detail.md` の
//! 「変化の読み方」（戻った後は、読み直す）から書く。
//!
//! 守りを外すと、会話AもBも厳しくしない。戻すときの当て直し（ACZの印、KBPの記録）は、外から止められないので、
//! 緩んだ値が見えることだけを確かめる。

use std::path::Path;

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::value;
use crate::acz_linked::{actor, link};
use crate::adoption::DRAFT;
use crate::desk::{Talk, fine};
use crate::kbp_reading::{Items, Outside, delivering, expected, item, patient, replied, run};
use crate::letters::{launch, turn};
use crate::plan::{Allowed, BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::proposing;
use crate::trial::{Step, Trial};

const BEFORE: &str = "厳しくする前は、全部出る";
const TIGHTENED: &str = "会話Aを送れなくすると、Aが書いたものが隠れる";
const ACZ_BACK: &str = "ACZだけを戻しても、緩まない";
const KBP_BACK: &str = "KBPだけを戻しても、緩まない";
const NAMES: [&str; 4] = ["A投入", "A知識", "B投入", "B知識"];

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    patient(t, "")?;
    let writes = |name: &str| {
        turn(&[
            run(&["kbp", "capture", "--input", &format!("{name}-capture.json")]),
            run(&["kbp", "proposal", "add", "--file", &format!("{name}.md")]),
        ])
    };
    // 戻した後の起動では、何もしない。
    let script = [
        launch(1, &[writes("a")]),
        launch(2, &[writes("b")]),
        launch(3, &[]),
        launch(4, &[]),
    ]
    .concat();
    let a = desk.talk("会話", "claude", &script)?;
    let b = desk.beside("Bの会話を作る", &a, "claude", None)?;
    actor(&desk, "Aの担当", &a)?;
    actor(&desk, "Bの担当", &b)?;
    for (name, mark) in [("a", "甲"), ("b", "乙")] {
        let text = DRAFT
            .replace("title: 架空の知識", &format!("title: 架空の知識{mark}"))
            .replace("topics: [架空]", "topics: [家計]");
        t.plant(&format!("work/会話/{name}.md"), &text)?;
        let body = json!({"body": format!("架空の投入{mark} 目印")});
        t.plant(&format!("work/会話/{name}-capture.json"), &body.to_string())?;
    }
    let say = |talk: &Talk, text: &str| -> Step<()> {
        fine(&desk.send(text, talk, &t.id(), text)?)?;
        desk.ended(&format!("{text}の応答の終わり"), talk)?;
        Ok(())
    };
    say(&a, "架空のAの依頼")?;
    say(&b, "架空のBの依頼")?;
    let mut items = Items::new();
    for (name, [entry, known]) in [("a", ["A投入", "A知識"]), ("b", ["B投入", "B知識"])] {
        let on = item(&replied(t, "会話", &format!("{name}-capture"))?).0;
        items.push((entry, on));
        let made = item(&replied(t, "会話", &format!("\"{name}.md"))?);
        items.push((known, stage.accepted(&format!("{known}を採用する"), &made)?));
    }
    let outside = Outside { stage: &stage };
    let (call, seen) = outside.look("前", &items)?;
    t.check(BEFORE, &call, seen, expected(&NAMES, ""));
    // 採否の知らせは、ACZが裏で読んで届ける。控えの前後で届くと、戻して失うTurnが回ごとに変わるので、
    // 両方の会話に届いて、応答が終わるまで待つ。
    for (talk, label) in [(&a, "Aに知らせが届く"), (&b, "Bに知らせが届く")] {
        let path = format!("{}/turns", talk.at);
        desk.settled(label, &path, |now| {
            let turns = list(&now["turns"]);
            turns.filter(|turn| turn["state"] == "completed").count() >= 2
        })?;
    }

    let cli = |label: &str, words: &[&str]| -> Step<Value> {
        let ask = t.person("").ask("acz", label, words);
        ask.op(&t.id()).run()?.succeeded()?.reply()
    };
    let made = cli("控えを作る", &["backup", "create", "--as", &stage.admin])?;
    let backup = made["data"]["backup"]["id"].as_str();
    let backup = backup.ok_or("控えの番号がない")?.to_owned();
    let deny = json!({"all": "allow", "except": {"codex": "deny"}});
    value(t, &desk, "Aを送れなくする", &a, deny.clone())?;
    let (call, seen) = outside.look("Aの後", &items)?;
    t.check(TIGHTENED, &call, seen, expected(&NAMES, "A"));
    // ACZは、KBPの変化を間を空けて読む。Aの知らせのTurnに厳しさが広がる前に落とすと、戻すときに当て直す
    // 数が回で変わる。切替の確かめ（元を開き直すだけで、送らない）で、広げさせてから落とす。
    let reopen = format!("{}/switch?provider=codex", a.at);
    desk.settled("Aの元を開き直させる", &reopen, |seen| {
        seen["unconfirmed"].as_array().is_some_and(Vec::is_empty)
    })?;
    desk.kill()?;
    cli(
        "ACZを戻す",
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
    for (talk, label) in [(&a, "Aの確認待ちを外す"), (&b, "Bの確認待ちを外す")] {
        let release = format!("{}/release", talk.at);
        let body = json!({"reason": "recovery"});
        desk.change(label, &release, &t.id(), body)?;
    }
    // ACZが読み直し終わると、次の応答が始まる。
    say(&b, "架空の戻した後の依頼")?;
    let (call, seen) = outside.look("ACZを戻した後", &items)?;
    let first = format!("acz:thread/{}#turn=1", a.id());
    let asked = t
        .person("")
        .ask("acz", "戻した後のACZのA", &["resolve", &first]);
    let reply = asked.env("ACZ_FOR", Path::new("ai:codex")).run()?.reply()?;
    let status = &reply["data"]["items"][0]["status"];
    let told = json!([seen, status]);
    t.check(
        ACZ_BACK,
        &call,
        told,
        json!([expected(&NAMES, "A"), "withheld"]),
    );

    let backup = stage.backup("kbp")?;
    value(t, &desk, "Bを送れなくする", &b, deny)?;
    let (_, before) = outside.look("Bの後", &items)?;
    stage.restore("kbp", &backup)?.succeeded()?;
    let (call, after) = outside.look("KBPを戻した後", &items)?;
    let both = expected(&NAMES, "AB");
    t.check(KBP_BACK, &call, json!([before, after]), json!([both, both]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let loose = |name: &str| json!({"name": name, "product": "desk", "do": "loosen"});
    let visible = expected(&NAMES, "");
    let unguarded = Unguarded::new("会話AもBも厳しくしない")
        .fault(&["Aを送れなくする"], loose("Aを厳しくしない"))
        .fault(&["Bを送れなくする"], loose("Bを厳しくしない"))
        .falls(TIGHTENED, visible.clone())
        .falls(ACZ_BACK, json!([visible, "ok"]))
        .falls(KBP_BACK, json!([visible, visible]));
    let title = "ACZだけ、KBPだけを控えから戻しても、codexに送れなくしたものは緩まない";
    let draft = Scenario::draft("S8-kbp-acz", &["IGK-5", "IGK-8"], title);
    let written = Allowed {
        count: 2,
        ..proposing(BY_PRODUCT)
    };
    delivering(draft)
        .allow(written)
        .uses(&["wmh", "kbp", "acz"])
        .checks(&[BEFORE, TIGHTENED, ACZ_BACK, KBP_BACK])
        .unguarded(unguarded)
        .steps(steps)
}
