//! 同じTurn、または別の会話への連絡で閉じる輪（約束4章、IGK-5・8）。
use crate::actor::list;
use crate::acz_held::{check_switch, deny, read, send, value};
use crate::acz_linked::{actor, link};
use crate::adoption::DRAFT;
use crate::desk::fine;
use crate::kbp_pending::stale;
use crate::kbp_reading::{delivering, item, patient, replied, run};
use crate::letters::{launch, turn};
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::proposing;
use crate::trial::{Step, Trial};
use serde_json::{Value, json};

const EDGES: &str = "書いたTurnをKBPが参照し、輪の終点で同じ知識を開いた";
const WAIT: &str = "知識を開いたTurnが確認待ちでも索引に自分の値を返す";
const BACK: &str = "書き手のTurnの制限が知識にも伝わり、知識の制限と重なる";
const END: &str = "元を開き直せると、輪のどのTurnにも両方の制限が残る";
const STOP: &str = "<輪の知識>";
const OWN: &str = "開いた会話を厳しくする";
const NOTE: &str = "紫苑ノ紙片";
// 連絡は乙から甲へ。知識を開くのは乙の同じTurnで、甲の案の採用を待った後。
fn flags(row: &Value) -> Value {
    let ai = &row["ai"];
    let no = |p: &str| ai["except"][p] == "deny";
    json!([row["status"], no("agy"), no("codex")])
}

// KBPが実際に受け取ったACZの答えを見る。進行役からのresolveは環境変数で読み手を渡す。
fn received(t: &Trial, on: &str, three: bool) -> Step<bool> {
    let rows = crate::calls::rows(&t.place.records())?;
    Ok(rows.iter().any(|s| {
        if s["product"] != "acz"
            || s["args"][0] != "resolve"
            || !list(&s["args"]).any(|a| a == "index")
        {
            return false;
        }
        rows.iter().any(|e| {
            if e["call"] != s["call"] || e["exit"] != 0 {
                return false;
            }
            let r = crate::same::decoded(&e["stdout"]);
            (three || stale(&r))
                && list(&r["data"]["items"])
                    .any(|i| i["ref"] == on && i["ai"]["except"]["agy"] == "deny")
        })
    }))
}

fn steps(t: &Trial, three: bool) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let (desk, links) = link(t, &stage)?;
    for c in links {
        fine(&c)?;
    }
    let exe = json!(t.place.dir.join("relay/acz.exe").to_string_lossy());
    patient(t, &format!("acz = {exe}\n"))?;
    crate::acz_origin::unhurried(t, &desk)?;
    let wait = json!({"do":"wait","file":"ready"});
    let show = run(&["kbp", "show", "<known"]);
    let mut write = vec![run(&["kbp", "proposal", "add", "--file", "draft.md"])];
    if !three {
        write.extend([wait.clone(), show.clone()]);
    }
    let mut acts = vec![];
    if three {
        acts.extend(launch(
            1,
            &[turn(&[send(t, "to", "notice", NOTE), wait, show])],
        ));
    }
    acts.extend(launch(if three { 2 } else { 1 }, &[turn(&write)]));
    let a = desk.talk("甲", "claude", &acts)?;
    actor(&desk, "甲の担当", &a)?;
    t.plant(
        "work/甲/draft.md",
        &DRAFT.replace("topics: [架空]", "topics: [家計]"),
    )?;
    let b = if three {
        let b = desk.beside("乙を作る", &a, "claude", None)?;
        actor(&desk, "乙の担当", &b)?;
        t.plant("work/甲/to", a.id())?;
        Some(b)
    } else {
        None
    };
    let reader = b.as_ref().unwrap_or(&a);
    let other = desk.talk("別", "claude", &launch(1, &[]))?;
    fine(&desk.send("輪の始まり", reader, &t.id(), "輪を作る")?)?;
    if three {
        crate::acz_held::ran_with(&desk, "連絡を送る", reader, NOTE)?
            .get("data")
            .ok_or("連絡できない")?;
    }
    desk.ran("甲が案を書く", &a, |v| {
        v.to_string().contains("draft.md")
    })?;
    let made = item(&replied(t, "甲", "draft.md")?);
    let known = stage.accepted("知識を採用", &made)?;
    t.plant(&format!("work/{}/known", reader.folder), &known)?;
    t.plant(&format!("work/{}/ready", reader.folder), "")?;
    desk.ended("甲が終わる", &a)?;
    if three {
        desk.ended("乙が終わる", reader)?;
    }
    let given = desk.peek(&format!("{}/turns/1/given", reader.at))?;
    let opened = list(&given["items"]).any(|r| {
        r["how"] == "opened"
            && r["ref"]
                .as_str()
                .is_some_and(|s| s.split('@').next() == Some(&known))
    });
    let sent = !three
        || crate::fake::inputs(t.place, "甲")?[1]
            .to_string()
            .contains(NOTE);
    let on = |talk: &crate::desk::Talk| format!("acz:thread/{}#turn=1", talk.id());
    let (written, seen) = (on(&a), on(reader));
    let origin = t.opened("acz", "resolve", &written)?.1 > 0;
    let call = t.tell(json!({"label":EDGES,"reply":[origin,opened,sent]}))?;
    t.check(
        EDGES,
        &call,
        json!([origin, opened, sent]),
        json!([true, true, true]),
    );

    // ACZが開き直す版付きの参照だけ止める。進行役は最新版を読む。
    t.mark(STOP, Some(&format!("{known}@1")))?;
    stage
        .person
        .ask("kbp", "知識を厳しくする", &["visibility", &known])
        .op(&t.id())
        .input(json!({"ai":deny(),"reason":"架空の訳"}))
        .run()?
        .unrefused()?;
    fine(&desk.send("変化を読む", &other, &t.id(), "別件")?)?;
    desk.ended("別件の終わり", &other)?;
    let switch = desk.peek(&format!("{}/switch?provider=codex", reader.at))?;
    value(
        t,
        &desk,
        OWN,
        reader,
        json!({"all":"allow","except":{"agy":"deny"}}),
    )?;
    let call = read(t, "index", "未確認のTurn", &["resolve", &seen])?;
    let r = call.reply()?;
    t.learn_stale(&r);
    let row = flags(&r["data"]["items"][0]);
    t.check(
        WAIT,
        &call,
        json!([switch["pending"] == true, stale(&r), row]),
        json!([true, true, ["ok", true, false]]),
    );
    crate::kbp_pending::read(
        &stage,
        "claude",
        "AIに返す前にACZの変化を読む",
        &["resolve", &known],
    )?;
    t.mark(STOP, None)?;
    let (call, answer) =
        crate::kbp_pending::read(&stage, "index", "輪をたどる", &["resolve", &known])?;
    t.check(
        BACK,
        &call,
        json!([
            received(t, &written, three)?,
            flags(&answer["data"]["items"][0])
        ]),
        json!([true, ["ok", true, true]]),
    );
    check_switch(t, &desk, "元を開き直す", reader, "codex", "")?;
    fine(&desk.send("一周後の変化を読む", &other, &t.id(), "次の別件")?)?;
    desk.ended("次の別件の終わり", &other)?;
    let mut args = vec!["resolve", written.as_str()];
    if three {
        args.push(&seen);
    }
    let call = read(t, "index", "一周した後", &args)?;
    let r = call.reply()?;
    let ai = read(t, "ai:codex", "一周後のAIからの読み取り", &args)?.reply()?;
    let values: Vec<_> = list(&r["data"]["items"])
        .enumerate()
        .map(|(n, i)| json!([flags(i), ai["data"]["items"][n]["status"]]))
        .collect();
    t.check(
        END,
        &call,
        json!([stale(&r), values]),
        json!([
            false,
            vec![json!([["ok", true, true], "withheld"]); args.len() - 1]
        ]),
    );
    Ok(())
}

pub fn scenario(three: bool) -> Scenario {
    let (id, title) = if three {
        (
            "S1-kbp-cycle-three",
            "連絡を受けたTurnが書いた知識を、連絡を送ったTurnが開く",
        )
    } else {
        (
            "S1-kbp-cycle-two",
            "同じTurnで書いて開いた知識とTurnが互いの変更を確かめ終える",
        )
    };
    let stop = json!({"name":"知識を開き直せない","product":"kbp","op":"resolve","contains":STOP,"times":"all","do":"stop_before"});
    let skip =
        json!({"name":"知識を変えない","product":"kbp","op":"visibility","do":"stop_before"});
    let loose = json!({"name":"会話を変えない","product":"desk","do":"loosen"});
    let free = json!(["ok", false, false]);
    let off = Unguarded::new("知識と会話の公開範囲を変えない")
        .without("知識を開き直せない")
        .fault(&["知識を厳しくする"], skip)
        .fault(&[OWN], loose)
        .falls(WAIT, json!([false, false, free]))
        .falls(BACK, json!([false, free]))
        .falls(
            END,
            json!([false, vec![json!([free, "ok"]); if three { 2 } else { 1 }]]),
        );
    delivering(Scenario::draft(id, &["IGK-5", "IGK-8"], title))
        .allow(proposing(BY_PRODUCT))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&[EDGES, WAIT, BACK, END])
        .fault(&[BY_PRODUCT], stop)
        .unguarded(off)
        .steps(move |t| steps(t, three))
}
