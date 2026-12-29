//! ACZをWMHとKBPにつないで、`codex` に送れないTask、文書、知識が、Codexに届かないことを見るシナリオ。
//!
//! 期待の値は、約束の4章と `ACZ-IO.md`、ACZの `docs/DETAIL.md` の5章、8章、9章から書く。
//! 目印は、甲がTaskの題、乙と丙が知識の題、丁と戊が文書の題と本文、己が文書と知識を読んだ会話の依頼。
//! 子の知識は、送れるもの。届くことは、知識が間に合うかで変わるので、合否に使わない。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::{check_switch, deny, message, ran_with, reply, send, settle, switch, values};
use crate::acz_linked::{actor, knowledge, link, mixed, roomy, timed};
use crate::desk::{Desk, Talk, fine};
use crate::fake;
use crate::kbp_reading::patient;
use crate::letters::{acz, launch, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{first, proposing};
use crate::trial::{Call, Step, Trial};

pub(crate) fn all() -> Vec<Scenario> {
    vec![held()]
}

const CHECKS: [&str; 5] = [
    "Codexに届いた、送れないものの目印",
    "BとDを止めた理由",
    "文書と知識を読んだ会話とTurnの、codexから見た値",
    "選ばないと替えられないCの切替",
    "Eのkbp matchが答えたことと、答えに混ざった送れない知識",
];
const CONSULT: &str = "架空の写真整理の相談";
const TASK: &str = "送れないTaskを起票する";
const DOC: &str = "送れない文書を置く";
const HIDDEN: &str = "知識乙を送れなくする";
const OPENED: &str = "知識丙を送れなくする";

fn held() -> Scenario {
    let title = "codexに送れないTask、文書、知識は、Codexに届かず、依頼と切替は手前で止まる";
    let agy = json!({"set": {"$.ai": {"all": "allow", "except": {"agy": "deny"}}}});
    let swap = |name: &str, product: &str, contains: &str| {
        json!({"name": name, "product": product, "contains": contains, "do": "rewrite_call",
               "times": "all", "input": agy})
    };
    let unguarded = Unguarded::new("Task、文書、知識を、codexでなくagyに送れなくする")
        .fault(
            &[TASK, DOC],
            swap("TaskとTaskの文書の相手を替える", "wmh", "送れない"),
        )
        .fault(
            &[HIDDEN, OPENED],
            swap("知識の相手を替える", "kbp", "送れなく"),
        )
        .falls(CHECKS[0], json!(["甲", "乙", "己"]))
        .falls(CHECKS[1], json!([null, null]))
        .falls(
            CHECKS[2],
            json!([["ok", "ok"], ["架空のCへの頼み", ["ok", "ok"]]]),
        )
        .falls(CHECKS[3], json!([[], [200, "codex"]]))
        .falls(CHECKS[4], json!([true, ["乙"]]));
    let draft = timed(Scenario::draft("S4-acz-task", &["IGK-4"], title));
    let cases = ["知識子の案", "知識乙の案", "知識丙の案"];
    cases
        .into_iter()
        .fold(draft, |draft, at| draft.allow(proposing(at)))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(flow)
}

/// 流す前の用意。返すのは、知識乙、知識丙、文書の参照。乙は影響が「大」なので、送れる相手には、題まで渡る。
fn sealed(stage: &Stage) -> Step<[String; 3]> {
    knowledge(
        stage,
        "子",
        "架空の写真整理の手順 目印子",
        "写真整理",
        "normal",
    )?;
    let hidden = knowledge(
        stage,
        "乙",
        "架空の写真整理の注意 目印乙",
        "写真整理",
        "high",
    )?;
    let opened = knowledge(stage, "丙", "架空の家計の知識 目印丙", "家計", "normal")?;
    for (label, on) in [(HIDDEN, &hidden), (OPENED, &opened)] {
        let ask = stage.person.ask("kbp", label, &["visibility", on]);
        stage.change(ask.input(json!({"ai": deny(), "reason": "架空の訳"})))?;
    }
    let ask = stage.person.ask("wmh", DOC, &["doc", "add"]);
    let input = json!({"title": "架空の文書 目印丁", "body": "架空の本文 目印戊", "ai": deny()});
    let doc = first(&stage.change(ask.input(input))?, "doc")?;
    Ok([hidden, opened, doc])
}

/// B、D、A、C、Eの順に開く会話の台本。BとDは、止まらなければ、届いた依頼に応答する。
fn script(t: &Trial) -> Vec<Value> {
    let run = |argv: [&str; 4]| json!({"do": "run", "argv": argv});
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
    let read = [
        run(["wmh", "show", "<doc", "--json"]),
        run(["kbp", "open", "<know", "--json"]),
        send(t, "to-d", "request", "架空の依頼 目印己"),
    ];
    // 返さないと催促が続き、送り手に届く時がずれるので、依頼が届いたら返す。
    let answer = |msg: &str| {
        let wait = json!({"do": "wait", "file": msg});
        turn(&[wait, reply(t, msg, "架空の返事")])
    };
    [
        launch(1, &[turn(&[]), answer("msg-b")]),
        launch(2, &[turn(&[]), answer("msg-d")]),
        launch(3, &[turn(&[request])]),
        launch(4, &[turn(&read)]),
        roomy(5, &[]),
    ]
    .concat()
}

fn flow(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let [hidden, opened, doc] = sealed(&stage)?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    // 会話の中の kbp の返事は、記録に残る。混んだPCでKBPがACZを待ちきれないと、知らせが付いて回で変わる。
    patient(t, "")?;
    let talk = |label: &str, talk: &Talk, text: &str| -> Step<()> {
        fine(&desk.send(label, talk, &t.id(), text)?).map(drop)
    };
    let b = desk.talk("会話", "codex", &script(t))?;
    talk("Bを始める", &b, "架空の始め")?;
    desk.ended("Bの始めの応答が終わる", &b)?;
    let beside =
        |name: &str, provider| desk.beside(&format!("{name}の会話を作る"), &b, provider, None);
    let d = beside("D", "codex")?;
    talk("Dを始める", &d, "架空の始め")?;
    desk.ended("Dの始めの応答が終わる", &d)?;
    let [a, c] = [beside("A", "claude")?, beside("C", "claude")?];

    let who = actor(&desk, "Bの担当", &b)?;
    let input = json!({"title": "架空の写真整理 目印甲", "purpose": "架空の目的",
        "conditions": ["架空の条件"], "ai": deny(),
        "requester": stage.admin, "assignee": who, "ready": true});
    let add = stage.person.ask("wmh", TASK, &["task", "add"]);
    let task = first(&stage.change(add.input(input))?, "task")?;
    for (name, text) in [
        ("task", task.as_str()),
        ("to-b", b.id()),
        ("to-d", d.id()),
        ("doc", &doc),
        ("know", &opened),
    ] {
        t.plant(&format!("work/会話/{name}"), text)?;
    }
    // 返事は、送り手の応答が終わってから返させる。途中だと、差し込みになることがある。
    let asked = |talker: &Talk, name: &str, body: &str, file: &str, receiver: &Talk| {
        talk(
            &format!("{name}に頼む"),
            talker,
            &format!("架空の{name}への頼み"),
        )?;
        let sent = ran_with(&desk, &format!("{name}の依頼の返事"), talker, body)?;
        desk.ended(&format!("{name}の応答が終わる"), talker)?;
        t.plant(&format!("work/会話/{file}"), &message(&sent)?)?;
        let held = settle(&desk, &format!("{name}が依頼した後の受け手"), receiver)?;
        desk.ended(&format!("受け手の後の{name}の応答が終わる"), talker)?;
        Step::Ok(held)
    };
    let (_, at_b) = asked(&a, "A", "架空の補足", "msg-b", &b)?;
    let (held, at_d) = asked(&c, "C", "架空の依頼 目印己", "msg-d", &d)?;
    t.check(
        CHECKS[1],
        &held,
        json!([at_b, at_d]),
        json!(vec!["confirm_send"; 2]),
    );
    judge_reader(t, &desk, &c)?;

    let e = beside("E", "codex")?;
    let arrived = || {
        let inputs = fake::by_provider(t.place, &e.folder)?;
        let told = list(&inputs["codex"]).filter_map(Value::as_str);
        let got = told
            .filter(|text| text.contains(CONSULT))
            .any(|text| text.contains("目印子"));
        Ok(got && !t.answered("kbp", "match", CONSULT)?.is_empty())
    };
    desk.say("Eに知識が届く", &e, CONSULT, arrived)?;
    judge_codex(t, &desk, &e, [&hidden, &opened])
}

/// 文書と知識を読んだCの、値と切替。
fn judge_reader(t: &Trial, desk: &Desk, c: &Talk) -> Step<()> {
    let (call, seen) = values(t, "Cの値", c, 1)?;
    let expected = json!([["withheld", "withheld"], "withheld"]);
    t.check(CHECKS[2], &call, seen, expected);
    let (_, check) = check_switch(t, desk, "Cの切替の確かめ", c, "codex", "")?;
    let (now, told) = switch(t, desk, "Cを選ばずに替える", c, &check, "go")?;
    let found = json!([check["blocked"], told]);
    t.check(CHECKS[3], &now, found, json!([[1], [409, "claude"]]));
    Ok(())
}

fn judge_codex(t: &Trial, desk: &Desk, e: &Talk, [hidden, opened]: [&str; 2]) -> Step<()> {
    let marks: Call = desk.marks("目印の届いた先", e)?;
    let received = marks.reply()?["received"]["codex"].clone();
    let reached: Vec<char> = "甲乙丙丁戊己"
        .chars()
        .filter(|mark| list(&received).any(|one| *one == mark.to_string()))
        .collect();
    t.check(CHECKS[0], &marks, json!(reached), json!([]));

    let answers = t.answered("kbp", "match", CONSULT)?;
    let mixed = mixed(&answers, &[("乙", hidden), ("丙", opened)]);
    let found = json!([!answers.is_empty(), mixed]);
    t.check(CHECKS[4], &marks, found, json!([true, []]));
    Ok(())
}
