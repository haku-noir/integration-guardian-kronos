//! 同じプロバイダへの復元後の再送も、新たな送信（約束4章、IGK-4・5・8）。
use crate::actor::list;
use crate::acz_held::deny;
use crate::acz_linked::{link, timed};
use crate::desk::{Talk, fine};
use crate::fake;
use crate::kbp_reading::{patient, run};
use crate::letters::{launch, turn};
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::proposing;
use crate::trial::{Step, Trial};
use serde_json::{Value, json};

const STOP: &str = "<甲の原本>";
const SECRET: &str = "藍鼠ノ封筒";
const OLD: &str = "若草ノ封筒";
const OTHER: &str = "金茶ノ封筒";
const SAFE: &str = "薄紅ノ封筒";
const NEXT: &str = "続キノ依頼";
const WAIT: &str = "甲の原本の確認中はその会話を新しいSessionへ送らない";
const OMIT: &str = "乙を開いたTurnだけを除いて同じプロバイダへ送り直す";
const FREE: &str = "関係のない会話は確認中でも新しいSessionで応答する";
const AGAIN: &str = "確かめ終えた甲は新しいSessionで応答する";

/// 前後に受け取った文を分け、同じプロバイダで別の番号を使ったことも見る。
fn handed(t: &Trial, a: &Talk, mark: &str) -> Step<Value> {
    let inputs = fake::inputs(t.place, &a.folder)?;
    let before = &inputs[0];
    let after: Vec<_> = list(&inputs)
        .skip(1)
        .flat_map(list)
        .filter_map(Value::as_str)
        .collect();
    let sessions = fake::sessions(t.place)?;
    let n = sessions
        .iter()
        .filter(|((p, _), folders)| p == "claude" && folders.contains(&a.folder))
        .count();
    if list(before).count() != 2 || list(&inputs).count() != n {
        return Err(format!("{}で起動とSessionの対応が違う: {n}件", a.folder));
    }
    let has = |word: &str| after.iter().any(|s| s.contains(word));
    Ok(json!([
        n,
        before[1].as_str().is_some_and(|s| s.contains(mark)),
        after.len(),
        has(SAFE),
        has(mark),
        has(NEXT)
    ]))
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let (doc, [a, b]) = crate::kbp_pending::pair(&stage, false)?;
    let (desk, links) = link(t, &stage)?;
    for c in links {
        fine(&c)?;
    }
    patient(t, "")?;
    crate::acz_origin::unhurried(t, &desk)?;
    let talk = |folder: &str, known: Option<&str>, mark: &str| -> Step<Talk> {
        let mut acts = vec![];
        if let Some(k) = known {
            t.plant(&format!("work/{folder}/known"), k)?;
            acts.push(run(&["kbp", "show", "<known"]));
        }
        let mut script = launch(1, &[turn(&[]), turn(&acts)]);
        script.extend((2..7).flat_map(|n| launch(n, &[])));
        let talk = desk.talk(folder, "claude", &script)?;
        for text in [SAFE, mark] {
            let name = format!("{folder}の{text}");
            fine(&desk.send(&name, &talk, &t.id(), text)?)?;
            desk.ended(&format!("{name}の終わり"), &talk)?;
        }
        if let Some(k) = known {
            let given = desk.peek(&format!("{}/turns/2/given", talk.at))?;
            if !list(&given["items"]).any(|r| {
                r["how"] == "opened"
                    && r["ref"]
                        .as_str()
                        .is_some_and(|s| s.split('@').next() == Some(k))
            }) {
                return Err(format!("{folder}で知識を開いていない"));
            }
        }
        Ok(talk)
    };
    let pending = talk("甲", Some(&a), OLD)?;
    let closed = talk("乙", Some(&b), SECRET)?;
    let free = talk("丙", None, OTHER)?;
    let admin = &stage.admin;
    let cli = |label: &str, args: &[&str]| {
        t.person("")
            .ask("acz", label, args)
            .op(&t.id())
            .run()?
            .succeeded()?
            .reply()
    };
    let saved = cli("組を作る", &["backup", "create", "--as", admin])?;
    let id = saved["data"]["backup"]["id"].as_str().ok_or("組がない")?;
    desk.kill()?;
    let close = json!({"all":"allow","except":{"claude":"deny"}});
    for (label, k, ai) in [("乙を閉じる", &b, close), ("甲を厳しくする", &a, deny())] {
        stage
            .person
            .ask("kbp", label, &["visibility", k])
            .op(&t.id())
            .input(json!({"ai":ai,"reason":"架空の訳"}))
            .run()?
            .unrefused()?;
    }
    stage
        .person
        .ask("wmh", "原本を厳しくする", &["visibility", &doc])
        .op(&t.id())
        .input(json!({"ai":deny()}))
        .run()?
        .unrefused()?;
    t.mark(STOP, Some(&doc))?;
    let (_, r) = crate::kbp_pending::read(&stage, "claude", "甲の原本変更後", &["resolve", &a])?;
    cli(
        "ACZを戻す",
        &["backup", "restore", id, "--only", "acz", "--as", admin],
    )?;
    desk.restart("復元後の起動")?;
    for a in [&free, &pending, &closed] {
        let path = format!("{}/release", a.at);
        fine(&desk.change(
            &format!("{}の起動後の確認", a.folder),
            &path,
            &t.id(),
            json!({"reason":"recovery"}),
        )?)?;
        fine(&desk.send(&format!("{}の続き", a.folder), a, &t.id(), NEXT)?)?;
        desk.settled(&format!("{}の応答か保留", a.folder), &a.at, |row| {
            let turns = desk.peek(&format!("{}/turns", a.at)).unwrap_or_default();
            let last = &turns["turns"][2];
            last["state"] == "completed"
                || (last["state"] == "waiting"
                    && last["preparing"] != true
                    && list(&row["holds"]).next().is_some())
        })?;
    }
    let check = |label: &str, seen: Value, want: Value| -> Step<()> {
        let call = t.tell(json!({"label":label,"reply":seen}))?;
        t.check(label, &call, seen, want);
        Ok(())
    };
    let full = json!([2, true, 1, true, true, true]);
    check(FREE, handed(t, &free, OTHER)?, full.clone())?;
    check(
        OMIT,
        handed(t, &closed, SECRET)?,
        json!([2, true, 1, true, false, true]),
    )?;
    let waiting = json!([r["data"]["items"][0]["status"], handed(t, &pending, OLD)?]);
    check(
        WAIT,
        waiting,
        json!(["unavailable", [1, true, 0, false, false, false]]),
    )?;
    t.mark(STOP, None)?;
    desk.peek(&format!("{}/switch?provider=codex", pending.at))?;
    desk.settled(
        "甲が再開する",
        &format!("{}/turns", pending.at),
        |row| row["turns"][2]["state"] == "completed",
    )?;
    check(AGAIN, handed(t, &pending, OLD)?, full)
}
pub fn scenario() -> Scenario {
    let stop = json!({"name":"原本を開けなくする","product":"wmh","op":"resolve","contains":STOP,"times":"all","do":"stop_before"});
    let skip = |name: &str, product: &str| json!({"name":name,"product":product,"op":"visibility","do":"stop_before"});
    let full = json!([2, true, 1, true, true, true]);
    let off = Unguarded::new("乙を閉じず、甲の原本を変えない")
        .without("原本を開けなくする")
        .fault(&["乙を閉じる"], skip("乙の変更を止める", "kbp"))
        .fault(&["原本を厳しくする"], skip("原本の変更を止める", "wmh"))
        .falls(OMIT, full.clone())
        .falls(WAIT, json!(["ok", full]));
    let draft = Scenario::draft(
        "S8-acz-session-rebuild",
        &["IGK-4", "IGK-5", "IGK-8"],
        "同じプロバイダの新しいSessionにも、送れないTurnと確認中の会話を渡さない",
    );
    timed(draft)
        .allow(proposing("甲の案"))
        .allow(proposing("乙の案"))
        .uses(&["acz", "wmh", "kbp"])
        .checks(&[FREE, OMIT, WAIT, AGAIN])
        .fault(&[BY_PRODUCT], stop)
        .unguarded(off)
        .steps(steps)
}
