//! 同じTurn、または別の会話のTurnの読み取りで閉じる輪（約束4章、IGK-5・8）。
use crate::actor::list;
use crate::acz_held::{check_switch, deny, read, value};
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

const EDGES: &str = "書いたTurnをKBPが参照し、同じ知識を開いたTurnから書き手に輪が閉じる";
const WAIT: &str = "知識を開いたTurnが確認待ちでも索引に自分の値を返す";
const BACK: &str = "書き手のTurnの制限が知識にも伝わり、知識の制限と重なる";
const END: &str = "元を開き直せると、輪のどのTurnにも両方の制限が残る";
const STOP: &str = "<輪の知識>";
const OWN: &str = "開いた会話を厳しくする";
const NOTE: &str = "紫苑ノ紙片";

fn flags(row: &Value) -> Value {
    let ai = &row["ai"];
    let no = |p: &str| ai["except"][p] == "deny";
    json!([row["status"], no("agy"), no("codex")])
}

// KBPが実際に受け取ったACZの答えを見る。進行役からのresolveは環境変数で読み手を渡す。
fn received(t: &Trial, on: &str) -> Step<bool> {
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
            stale(&r)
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
    // 甲は最初のTurnを終えず、採用後（3件なら乙のTurn完了後）まで待つ。
    let close = if three {
        crate::letters::acz(&["thread", "read", "<target"])
    } else {
        show.clone()
    };
    let write = [
        run(&["kbp", "proposal", "add", "--file", "draft.md"]),
        wait,
        close,
    ];
    let mut acts = launch(1, &[turn(&write)]);
    if three {
        acts.extend(launch(2, &[turn(&[show])]));
    }
    let a = desk.talk("甲", "claude", &acts)?;
    actor(&desk, "甲の担当", &a)?;
    t.plant(
        "work/甲/draft.md",
        &DRAFT.replace("topics: [架空]", "topics: [家計]"),
    )?;
    let b = if three {
        let b = desk.beside("乙を作る", &a, "claude", None)?;
        actor(&desk, "乙の担当", &b)?;
        Some(b)
    } else {
        None
    };
    let reader = b.as_ref().unwrap_or(&a);
    let other = desk.talk("別", "claude", &launch(1, &[]))?;
    fine(&desk.send("輪の始まり", &a, &t.id(), "輪を作る")?)?;
    desk.ran("甲が案を書く", &a, |v| {
        v.to_string().contains("draft.md")
    })?;
    let made = item(&replied(t, "甲", "draft.md")?);
    let known = stage.accepted("知識を採用", &made)?;
    let on = |talk: &crate::desk::Talk| format!("acz:thread/{}#turn=1", talk.id());
    let (written, seen) = (on(&a), on(reader));
    t.plant("work/甲/known", &known)?;
    if let Some(b) = &b {
        fine(&desk.send("乙が知識を開く", b, &t.id(), NOTE)?)?;
        desk.ended("乙が終わる", b)?;
        t.plant("work/甲/target", &seen)?;
    }
    t.plant("work/甲/ready", "")?;
    desk.ended("甲が終わる", &a)?;
    let given = desk.peek(&format!("{}/turns/1/given", reader.at))?;
    let opened = list(&given["items"]).any(|r| {
        r["how"] == "opened"
            && r["ref"]
                .as_str()
                .is_some_and(|s| s.split('@').next() == Some(&known))
    });
    let closed = if three {
        let answer = replied(t, "甲", &seen)?;
        let turn = &answer["data"]["turns"][0];
        answer["ok"] == true
            && answer["data"]["ref"] == seen
            && turn["no"] == 1
            && turn["state"] == "completed"
            && list(&turn["utterances"]).any(|line| line["text"] == NOTE)
    } else {
        reader.id() == a.id()
    };
    let origin = t.opened("acz", "resolve", &written)?.1 > 0;
    let call = t.tell(json!({"label":EDGES,"reply":[origin,opened,closed]}))?;
    t.check(
        EDGES,
        &call,
        json!([origin, opened, closed]),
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
        json!([received(t, &written)?, flags(&answer["data"]["items"][0])]),
        json!([true, ["ok", true, true]]),
    );
    check_switch(t, &desk, "元を開き直す", reader, "codex", "")?;
    fine(&desk.send("一周後の変化を読む", &other, &t.id(), "次の別件")?)?;
    desk.ended("次の別件の終わり", &other)?;
    // 別件の準備で同じ通知を読み直すと、いったん開いた元も再び確認待ちになる。
    // 別件の応答終了と、知識を開いた会話の再確認終了は別に待つ。
    let path = format!("{}/switch?provider=codex", reader.at);
    desk.settled("一周後の再確認が終わる", &path, |s| {
        s["pending"] == false
    })?;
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
            "知識を書いたTurnが、その知識を開き終えた別の会話のTurnを読む",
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
