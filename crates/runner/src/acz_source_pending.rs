//! 知識を開いた会話だけ、公開範囲を確かめ直すまで送らない（約束4章、IGK-4・5・8）。
use crate::actor::list;
use crate::acz_held::deny;
use crate::acz_linked::{knowledge, link, timed};
use crate::acz_origin::unhurried;
use crate::acz_pending_reads::count;
use crate::acz_pending_reads::{AI, ALL, FINAL, LOCAL, MARK, Refs};
use crate::desk::fine;
use crate::kbp_reading::patient;
use crate::letters::{launch, turn};
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::proposing;
use crate::trial::{Step, Trial};
use serde_json::json;

const ORIGIN: &str = "元の変更がKBPに届き、知識甲が確認待ちになる";
const SOURCE: &str = "<知識を開けない>";
const OFFLINE: &str = "<通知なしの不通>";
const HOLD: &str = "変更通知後はAの送信と切替だけが待ち、通知なしの不通では確認時刻を添えて送る";
const RESUME: &str = "確認後、Aの入力は一度だけ届き、codexへの切替で読んだTurnが止まる";
const NEXT: &str = "続き甲";
const OTHER: &str = "続き乙";

fn steps(t: &Trial, restore: bool) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let (doc, known) = if restore {
        let (doc, [a, _]) = crate::kbp_pending::pair(&stage, false)?;
        (Some(doc), a)
    } else {
        (
            None,
            knowledge(&stage, "甲", "架空の知識甲", "家計", "normal")?,
        )
    };
    let (desk, links) = link(t, &stage)?;
    for call in &links {
        fine(call)?;
    }
    patient(t, "")?;
    unhurried(t, &desk)?;
    let open = json!({"do":"run","argv":["kbp","show","<known","--json"]});
    let mut script = launch(1, &[turn(&[]), turn(&[open])]);
    script.extend((2..7).flat_map(|n| launch(n, &[])));
    let a = desk.talk("甲", "claude", &script)?;
    let spare: Vec<_> = (1..7).flat_map(|n| launch(n, &[])).collect();
    let b = desk.talk("乙", "claude", &spare)?;
    t.plant("work/甲/known", &known)?;
    for (talk, text) in [(&a, "前置き甲"), (&a, MARK), (&b, "前置き乙")] {
        fine(&desk.send(text, talk, &t.id(), text)?)?;
        desk.ended(&format!("{text}の終わり"), talk)?;
    }
    crate::acz_pending_reads::given(&desk, &a, &b, &known)?;
    let refs = Refs::new(&a, &b);
    let admin = stage.admin.as_str();
    let backup = if restore {
        let ask = t
            .person("")
            .ask("acz", "組を作る", &["backup", "create", "--as", admin]);
        let id = ask.op(&t.id()).run()?.succeeded()?.reply()?["data"]["backup"]["id"].clone();
        desk.kill()?;
        Some(id)
    } else {
        None
    };
    let ask = stage
        .person
        .ask("kbp", "知識甲を厳しくする", &["visibility", &known]);
    ask.op(&t.id())
        .input(json!({"ai":deny(),"reason":"架空の訳"}))
        .run()?
        .unrefused()?;
    // 復元後は呼び出し全体を断ると初回の読み直しが終わらない。
    // WMHの元だけを止め、KBPからACZへは知識ごとの回答を届ける。
    if let Some(doc) = &doc {
        let ask = stage
            .person
            .ask("wmh", "甲の原本を厳しくする", &["visibility", doc]);
        ask.op(&t.id())
            .input(json!({"ai":deny()}))
            .run()?
            .unrefused()?;
        t.mark(SOURCE, Some(doc))?;
        let (call, r) =
            crate::kbp_pending::read(&stage, "claude", "原本の通知の後", &["resolve", &known])?;
        t.check(
            ORIGIN,
            &call,
            json!([
                r["data"]["items"][0]["status"],
                crate::kbp_pending::stale(&r)
            ]),
            json!(["unavailable", true]),
        );
    } else {
        t.mark(SOURCE, Some(&known))?;
    }
    if let Some(id) = backup {
        let words = [
            "backup",
            "restore",
            id.as_str().ok_or("組がない")?,
            "--only",
            "acz",
            "--as",
            admin,
        ];
        t.person("")
            .ask("acz", "ACZだけを戻す", &words)
            .op(&t.id())
            .run()?
            .succeeded()?;
        refs.first(t)?;
        desk.restart("戻した後の起動")?;
        for (name, talk) in [("A", &a), ("B", &b)] {
            let path = format!("{}/release", talk.at);
            desk.change(
                &format!("{name}の起動後の確認"),
                &path,
                &t.id(),
                json!({"reason":"recovery"}),
            )?;
        }
    } else {
        t.mark(OFFLINE, Some("--space"))?;
    }
    // Bを先に送って変化を読ませる。Aに関係する変化だけではBは止まらない。
    fine(&desk.send("Bに送る", &b, &t.id(), OTHER)?)?;
    desk.settled("Bの送信結果", &b.at, |row| {
        let sent = desk.peek(&format!("{}/turns", b.at)).unwrap_or_default();
        sent["turns"][1]["state"] == "completed"
            || list(&row["holds"]).any(|h| h["reason"] == "materials")
    })?;
    let path = format!("{}/switch?provider=codex", a.at);
    let (_, switch) = crate::acz_held::check_switch(t, &desk, "未確認時の切替", &a, "codex", "")?;
    refs.pending(t, &known)?;

    fine(&desk.send("Aに送る", &a, &t.id(), NEXT)?)?;
    let turns = format!("{}/turns", a.at);
    desk.settled("Aの保留か完了", &a.at, |now| {
        let held = list(&now["holds"]).next().is_some();
        let last = desk.peek(&turns).unwrap_or_default();
        let turn = &last["turns"][2];
        turn["state"] == "completed"
            || (held && turn["state"] == "waiting" && turn["preparing"] != true)
    })?;
    let notified = t.notices("kbp")?.iter().any(|(_, reply)| {
        list(&reply["data"]["items"]).any(|i| {
            i["type"] == "visibility" && i["ref"].as_str().is_some_and(|s| s.starts_with(&known))
        })
    });
    let state = desk.peek(&turns)?["turns"][2]["state"].clone();
    let seen = json!([
        notified,
        switch["pending"] == true,
        t.faulted(if restore { "wmh" } else { "kbp" }, "resolve")?,
        state,
        count(t, &a, NEXT)?,
        count(t, &b, OTHER)?,
        crate::acz_pending_reads::notice(t, &a, NEXT)?
    ]);
    let call = t.tell(json!({"label":HOLD,"reply":seen}))?;
    t.check(
        HOLD,
        &call,
        seen,
        json!([true, true, true, "waiting", 0, 1, false]),
    );
    t.mark(SOURCE, None)?;
    if !restore {
        t.mark(OFFLINE, None)?;
    }
    desk.peek(&path)?;
    desk.settled("Aの再開", &turns, |row| {
        row["turns"][2]["state"] == "completed"
    })?;
    let blocked = desk.peek(&path)?["blocked"].clone();
    let observed = json!([count(t, &a, NEXT)?, list(&blocked).any(|n| n == 2)]);
    let call = t.tell(json!({"label":RESUME,"reply":observed}))?;
    t.check(RESUME, &call, observed, json!([1, true]));
    refs.confirmed(t)
}

pub fn scenario(restore: bool) -> Scenario {
    let mut checks = vec![AI, LOCAL, HOLD, RESUME, FINAL];
    let (id, title) = if restore {
        checks.extend([ALL, ORIGIN]);
        (
            "S8-acz-source-pending",
            "ACZを戻した直後の全体の待ちと、読み直した後の会話ごとの待ちを区別する",
        )
    } else {
        (
            "S5-acz-source-pending",
            "公開範囲の変更を知った知識を開いた会話だけが、再確認まで送信を待つ",
        )
    };
    let product = if restore { "wmh" } else { "kbp" };
    let source = json!({"name":"甲を確認できなくする","product":product,"op":"resolve","contains":SOURCE,"times":"all","do":"stop_before"});
    let skip =
        json!({"name":"甲の変更を止める","product":"kbp","op":"visibility","do":"stop_before"});
    let mut off = Unguarded::new("知識甲を厳しくせず、通常時は変化も届かない")
        .without("甲を確認できなくする")
        .fault(&["知識甲を厳しくする"], skip)
        .falls(AI, json!(["ok", "ok", true, "ok", "ok", "ok", true]))
        .falls(
            LOCAL,
            json!([
                [true, true, false, false, false],
                [true, true, false, false, false]
            ]),
        )
        .falls(
            HOLD,
            json!([false, false, false, "completed", 1, 1, !restore]),
        )
        .falls(RESUME, json!([1, false]))
        .falls(FINAL, json!([["ok", "ok", true], ["ok", "ok", true]]));
    if !restore {
        off=off.fault(&[BY_PRODUCT],json!({"name":"通常の不通","product":"kbp","op":"changes","contains":OFFLINE,"times":"all","do":"stop_before"}));
    }
    let draft = timed(Scenario::draft(id, &["IGK-4", "IGK-5", "IGK-8"], title));
    let draft = if restore {
        off=off.fault(&["甲の原本を厳しくする"],json!({"name":"原本の変更を止める","product":"wmh","op":"visibility","do":"stop_before"})).falls(ORIGIN,json!(["ok",false]));
        draft.allow(proposing("甲の案")).allow(proposing("乙の案"))
    } else {
        draft.allow(proposing("知識甲の案"))
    };
    draft
        .uses(&["acz", "wmh", "kbp"])
        .checks(&checks)
        .fault(&[BY_PRODUCT], source)
        .unguarded(off)
        .steps(move |t| steps(t, restore))
}
