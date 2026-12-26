//! ACZをWMHとKBPにつないで、読めない間と、戻った後を見るシナリオ。
//!
//! 期待の値は、約束の4章「後から `deny` に変わったとき」と、ACZの `docs/DETAIL.md` の8章と11章から書く。
//! 読めないことは、中継役が断って起こす。混んでACZが打ち切った入力は、見ずに送り直す（[`told`]）。
//! 目印は、甲がTaskの題、乙が目的、丁が直した目的。

use serde_json::{Value, json};

use crate::acz_held::{deny, message, ran_with, settle};
use crate::acz_linked::{actor, link, roomy, timed, told};
use crate::desk::{Desk, Talk, fine, idle};
use crate::letters::{acz, launch, turn};
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::first;
use crate::trial::{Step, Trial};

pub(crate) fn all() -> Vec<Scenario> {
    vec![down(), dated()]
}

const CHECKS: [&str; 5] = [
    "Taskを読めない間の、依頼の最初のTurn",
    "戻った後に、TaskがBに届いた回数",
    "TaskとKBPを読めない間の、続きのTurn",
    "戻った後の、直したTask",
    "厳しくしたことを知った後に、Taskを読めない間",
];
/// 中継役の行の印。値を入れている間だけ、断る。
const BRIEF: &str = "<briefを断る>";
const MATCH: &str = "<matchを断る>";
const ON: Option<&str> = Some("--space");
const TASK: &str = "Taskを起票する";
const TIGHTEN: &str = "Taskを送れなくする";
/// ACZが入力に書く、読めなかったわけ。終わりは、中継役の断りの文。
const UNSURE: &str = "今は確かめられない：中継役が起こした断り";
const UNREAD: &str = "（取得できなかった：中継役が起こした断り）";

fn down() -> Scenario {
    let title = "読めない間は前の版に断りを添え、戻れば読み直し、知った厳しい値は守る";
    let agy = json!({"name": "送れない相手を替える", "product": "wmh", "op": "visibility",
        "do": "rewrite_call", "input": {"set": {"$.ai": {"all": "allow", "except": {"agy": "deny"}}}}});
    let unguarded = Unguarded::new("読むのを断らず、Taskはcodexでなくagyに送れなくする")
        .without("briefを断る")
        .without("matchを断る")
        .fault(&[TASK], paused())
        .fault(&[TIGHTEN], agy)
        .falls(CHECKS[0], json!([null, 1]))
        .falls(CHECKS[2], json!([null, false, false]))
        .falls(CHECKS[4], json!([null, null, true]));
    timed(Scenario::draft("S6-acz-link", &["IGK-6"], title))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&CHECKS)
        .fault(&[BY_PRODUCT], refuse("briefを断る", "wmh", "brief", BRIEF))
        .fault(&[BY_PRODUCT], refuse("matchを断る", "kbp", "match", MATCH))
        .unguarded(unguarded)
        .steps(flow)
}

/// 中継役が、呼び出しを断る行。
fn refuse(name: &str, product: &str, op: &str, mark: &str) -> Value {
    json!({"name": name, "product": product, "op": op, "contains": mark, "do": "refuse",
           "code": "unavailable", "times": "all"})
}

/// 守りを外す前の比べ方を終える、進行役の呼び出し。
fn paused() -> Value {
    json!({"name": "起票を1ミリ秒待たせる", "product": "wmh", "op": "task add",
           "do": "delay", "when": "call", "ms": 1})
}

/// Codexに届いた入力のうち、`words` があるものの数。
fn count(t: &Trial, talk: &Talk, words: &str) -> Step<usize> {
    let inputs = crate::fake::by_provider(t.place, &talk.folder)?;
    let texts = crate::actor::list(&inputs["codex"]).filter_map(Value::as_str);
    Ok(texts.filter(|text| text.contains(words)).count())
}

/// つないだ場所と、担当がBのTask。Aは、まだ依頼を送っていない。
struct Arranged<'t> {
    stage: Stage<'t>,
    desk: Desk<'t>,
    a: Talk,
    b: Talk,
    task: String,
}

fn arranged<'t>(t: &'t Trial<'t>) -> Step<Arranged<'t>> {
    let stage = Stage::new(t, true)?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    let request = acz(&[
        "send",
        "--to",
        "<to-b",
        "--kind",
        "request",
        "--task",
        "<task",
        "--body",
        "架空の補足",
        "--op",
        &t.id(),
    ]);
    // 返事は、引き受けるだけ。Taskは、会話の今の仕事のまま残り、催促が1回届く。
    let op = t.id();
    let accept = [
        json!({"do": "wait", "file": "msg"}),
        acz(&["reply", "<msg", "--as", "accept", "--op", &op]),
    ];
    let script = [
        roomy(1, &[turn(&[]), turn(&accept)]),
        launch(2, &[turn(&[request])]),
    ];
    let b = desk.talk("会話", "codex", &script.concat())?;
    desk.say("Bを始める", &b, "架空の始め", || Ok(true))?;
    desk.ended("Bの始めの応答が終わる", &b)?;
    let who = actor(&desk, "Bの担当", &b)?;
    let input = json!({"title": "架空の写真整理 目印甲", "purpose": "架空の目的 目印乙",
        "conditions": ["架空の条件"], "requester": stage.admin, "assignee": who, "ready": true});
    let add = stage.person.ask("wmh", TASK, &["task", "add"]);
    let task = first(&stage.change(add.input(input))?, "task")?;
    let a = desk.beside("Aの会話を作る", &b, "claude", None)?;
    t.plant("work/会話/task", &task)?;
    t.plant("work/会話/to-b", b.id())?;
    Ok(Arranged {
        stage,
        desk,
        a,
        b,
        task,
    })
}

/// Aに依頼を送らせる。
fn requested(t: &Trial, desk: &Desk, a: &Talk) -> Step<()> {
    fine(&desk.send("Aに頼む", a, &t.id(), "架空の頼み")?)?;
    let sent = ran_with(desk, "Aの依頼の返事", a, "架空の補足")?;
    t.plant("work/会話/msg", &message(&sent)?).map(drop)
}

/// 催促が届いたか。届くまで待てば、受け手の依頼の応答は終わっている。
fn reminded(t: &Trial, b: &Talk) -> bool {
    count(t, b, "ACZからの知らせ").is_ok_and(|n| n > 0)
}

fn flow(t: &Trial) -> Step<()> {
    let Arranged {
        stage,
        desk,
        a,
        b,
        task,
    } = arranged(t)?;
    t.mark(BRIEF, ON)?;
    requested(t, &desk, &a)?;
    let held =
        |now: &Value| crate::actor::list(&now["holds"]).any(|hold| hold["reason"] == "materials");
    // 混んで打ち切られただけの確認待ちは、数えない。
    let refused = || t.faulted("wmh", "brief").unwrap_or(false);
    let call = desk.until("Bが止まる", &b.at, |now| {
        (held(now) && refused()) || (reminded(t, &b) && idle(now))
    })?;
    let reason = call.reply()?["holds"][0]["reason"].clone();
    let found = json!([reason, count(t, &b, "目印乙")?]);
    t.check(CHECKS[0], &call, found, json!(["materials", 0]));

    t.mark(BRIEF, None)?;
    let call = desk.until("Bに渡る", &b.at, |now| reminded(t, &b) && idle(now))?;
    t.check(CHECKS[1], &call, json!(count(t, &b, "目印乙")?), json!(1));
    later(t, &desk, &stage, &b, &task)
}

/// Taskが渡った後の、続きのTurn。
fn later(t: &Trial, desk: &Desk, stage: &Stage, b: &Talk, task: &str) -> Step<()> {
    let has = |input: &Option<String>, words: &str| {
        input.as_deref().is_some_and(|text| text.contains(words))
    };
    t.mark(BRIEF, ON)?;
    t.mark(MATCH, ON)?;
    let input = told(t, desk, b, "架空の写真整理の続き", true)?;
    let (call, reason) = settle(desk, "読めない間のB", b)?;
    let last = has(&input, &format!("目印甲（{task}@1）")) && has(&input, UNSURE);
    let found = json!([reason, last, has(&input, UNREAD)]);
    t.check(CHECKS[2], &call, found, json!([null, true, true]));
    t.mark(BRIEF, None)?;
    t.mark(MATCH, None)?;

    let edit = stage
        .person
        .ask("wmh", "Taskを直す", &["task", "edit", &format!("{task}@1")]);
    stage.change(edit.input(json!({"purpose": "架空の直した目的 目印丁"})))?;
    told(t, desk, b, "架空の直した後の続き", false)?;
    let (call, _) = settle(desk, "直した後のB", b)?;
    // 送り直すと、直したTaskは、初めに読めた回にだけ載る。
    let new = count(t, b, &format!("{task}@2）"))? > 0 && count(t, b, "目印丁")? > 0;
    t.check(CHECKS[3], &call, json!(new), json!(true));

    let hide = stage.person.ask("wmh", TIGHTEN, &["visibility", task]);
    stage.change(hide.input(json!({"ai": deny()})))?;
    told(t, desk, b, "架空の厳しくした後の続き", false)?;
    let (_, first) = settle(desk, "厳しくした後のB", b)?;
    t.mark(BRIEF, ON)?;
    let input = told(t, desk, b, "架空の読めない間の続き", false)?;
    let (call, second) = settle(desk, "読めない間も確認待ちのB", b)?;
    let found = json!([first, second, input.is_some()]);
    let expected = json!(["confirm_send", "confirm_send", false]);
    t.check(CHECKS[4], &call, found, expected);
    Ok(())
}

const DATED: [&str; 1] = ["TaskとKBPを読めない間の送りで、warningsに時刻がある"];

fn dated() -> Scenario {
    let title = "読めない間に送ると、いつ確かめた値かを warnings に示す";
    let unguarded = Unguarded::new("読むのを断らない")
        .without("briefを断る")
        .without("matchを断る")
        .fault(&[TASK], paused())
        .falls(DATED[0], json!(false));
    timed(Scenario::draft("S6-acz-link-time", &["IGK-6"], title))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&DATED)
        .fault(&[BY_PRODUCT], refuse("briefを断る", "wmh", "brief", BRIEF))
        .fault(&[BY_PRODUCT], refuse("matchを断る", "kbp", "match", MATCH))
        .unguarded(unguarded)
        .steps(timing)
}

/// どこかの `warnings` に、日時があるか。
fn has_time(reply: &Value) -> bool {
    let time = |value: &Value| {
        let text = value.to_string();
        let shape = "0000-00-00T00:00";
        text.as_bytes().windows(shape.len()).any(|part| {
            let same = |(c, s): (&u8, u8)| {
                if s == b'0' {
                    c.is_ascii_digit()
                } else {
                    *c == s
                }
            };
            part.iter().zip(shape.bytes()).all(same)
        })
    };
    match reply {
        Value::Object(map) => map
            .iter()
            .any(|(key, value)| (key == "warnings" && time(value)) || has_time(value)),
        Value::Array(items) => items.iter().any(has_time),
        _ => false,
    }
}

fn timing(t: &Trial) -> Step<()> {
    let Arranged { desk, a, b, .. } = arranged(t)?;
    requested(t, &desk, &a)?;
    desk.until("Bに渡る", &b.at, |now| reminded(t, &b) && idle(now))?;
    t.mark(BRIEF, ON)?;
    t.mark(MATCH, ON)?;
    let sent = desk.send("読めない間に送る", &b, &t.id(), "架空の写真整理の続き")?;
    // 混むと、中継役が断る前にACZが打ち切る。断りが届くまで、同じ文を送り直す。
    told(t, &desk, &b, "架空の写真整理の続き", true)?;
    let row = desk.ended("読めない間のB", &b)?;
    // 画面の口のどこに `warnings` を置くかは、約束で決まらないので、送りに関わる返事を全部見る。
    // Turnの一覧は、送り直した回数で変わるので、初めに送ったTurnの分を読む。
    let path = format!("{}/turns/4/given", b.at);
    let given = desk.call("Bに渡したもの", "GET", &path, None)?;
    let seen = [fine(&sent)?, row.reply()?.clone(), fine(&given)?];
    let found = seen.iter().any(has_time);
    t.check(DATED[0], &row, json!(found), json!(true));
    Ok(())
}

#[test]
fn only_times_inside_warnings_count() {
    let at = "2030-04-01T10:20:00.000Z";
    assert!(has_time(
        &json!({"items": [{"warnings": [{"message": format!("{at} に確かめた")}]}]})
    ));
    assert!(!has_time(&json!({"at": at, "warnings": []})));
    assert!(!has_time(&json!({"warnings": ["今は確かめられない"]})));
}
