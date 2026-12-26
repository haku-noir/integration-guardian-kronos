//! 送れない依頼と返信が、Codexの会話の手前で止まるシナリオ（S4）。
//!
//! 期待の値は、約束の4章「送るとき」「届けないと決めたとき」「送れないと、分かってよい範囲」と、ACZの
//! `docs/DETAIL.md` の5章、`docs/design.md` から書く。
//!
//! 送れないものには、目印を付ける。甲はAが書いた依頼と連絡、乙はAが返した本文、丙はAを
//! `acz thread read` で開いたDが書いた依頼と連絡。連絡と、Cへの返信は、送れる相手に届く。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::{
    arrived, deny, message, ran_with, reached, reply, seen_line, send, settle, told, value,
    withhold,
};
use crate::acz_switch::talked;
use crate::desk::{Desk, Talk, fine};
use crate::letters::{acz, launch, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::trial::{Step, Trial};

pub(crate) fn all() -> Vec<Scenario> {
    vec![held()]
}

const CHECKS: [&str; 7] = [
    "目印が届いた先",
    "Bを止めた理由",
    "送ってよいかの確認の知らせの数",
    "待っている側に届いた、返信か依頼の囲みと、本文のない知らせの数",
    "送れる依頼がcodexに届いた回数",
    "止まった相手と不明の相手への、送信の警告",
    "届けないと決めた後、Bの様子と時刻は、写しの前のまま",
];

fn held() -> Scenario {
    let title = "送れない依頼と返信はCodexの会話の手前で止まり、届けないと、送った側には届かなかったことだけが届く";
    let everywhere = json!(["claude", "codex"]);
    let marks = json!({"甲": everywhere, "乙": everywhere, "丙": everywhere});
    let unguarded = Unguarded::new("Aを、agyだけに送れなくする")
        .fault(
            &["Aを送れなくする"],
            json!({"name": "送れなくする相手を替える", "product": "desk", "do": "other_reader"}),
        )
        .falls(CHECKS[0], marks)
        .falls(CHECKS[1], json!([null, null, null]))
        .falls(CHECKS[2], 0)
        .falls(CHECKS[3], json!([[1, 0], [0, 1], [0, 1]]))
        .falls(CHECKS[5], json!([[], ["receiver_held"], false]))
        .falls(CHECKS[6], json!([false, false]));
    Scenario::draft("S4-acz-message", &["IGK-4"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(flow)
}

fn flow(t: &Trial) -> Step<()> {
    let desk = Desk::open(t)?;
    desk.overlapping();
    let status = turn(&[acz(&["thread", "status", "<to-b"])]);
    let wait = |file: &str| json!({"do": "wait", "file": file});
    let request = |to: &str, body: &str| send(t, to, "request", body);
    let notice = |body: &str| send(t, "to-c", "notice", body);
    // Bは、依頼を受けるたびに、返さないまま催促まで進むので、応答を多めに置く。
    let mut receiver = vec![turn(&[]), turn(&[request("to-a", "架空の依頼 逆")])];
    receiver.extend(std::iter::repeat_with(|| turn(&[])).take(8));
    // 開いた順に、様子を見るF、B、C、A、不明になるE、D。
    let script = [
        launch(1, &[turn(&[]), status.clone(), status]),
        launch(2, &receiver),
        launch(3, &[turn(&[request("to-a", "架空の問い合わせ")])]),
        launch(
            4,
            &[
                turn(&[wait("msg-c"), reply(t, "msg-c", "架空の答え 目印乙")]),
                turn(&[wait("msg-b"), reply(t, "msg-b", "架空の返事 目印乙")]),
                turn(&[
                    notice("架空の連絡 目印甲"),
                    wait("go-b"),
                    request("to-b", "架空の依頼 目印甲"),
                ]),
            ],
        ),
        vec![
            json!({"do": "launch", "n": 5}),
            json!({"do": "await_input"}),
            json!({"do": "exit", "code": 1}),
        ],
        launch(
            6,
            &[turn(&[
                request("to-b", "架空の送れる依頼"),
                request("to-e", "架空の別の依頼"),
                wait("go-read"),
                acz(&["thread", "read", "<ref-a"]),
                notice("架空の写しの連絡 目印丙"),
                request("to-b", "架空の写しの依頼 目印丙"),
            ])],
        ),
    ];
    let f = desk.talk("会話", "codex", &script.concat())?;
    let beside = |name: &str, provider: &str| {
        desk.beside(&format!("{name}の会話を作る"), &f, provider, None)
    };
    let b = beside("B", "codex")?;
    let [c, a, e, d] = [
        beside("C", "claude")?,
        beside("A", "claude")?,
        beside("E", "claude")?,
        beside("D", "claude")?,
    ];
    for (name, talk) in [("to-a", &a), ("to-b", &b), ("to-c", &c), ("to-e", &e)] {
        t.plant(&format!("work/会話/{name}"), talk.id())?;
    }
    t.plant("work/会話/ref-a", &format!("acz:thread/{}", a.id()))?;
    let ask =
        |label: &str, talk: &Talk, text: &str| fine(&desk.send(label, talk, &t.id(), text)?);
    // 送った依頼の番号を、後で返す側の台本に渡す。
    let number = |label: &str, talk: &Talk, body: &str, file: &str| -> Step<String> {
        let id = message(&ran_with(&desk, label, talk, body)?)?;
        t.plant(&format!("work/会話/{file}"), &id)?;
        Ok(id)
    };

    value(t, &desk, "Aを送れなくする", &a, deny())?;
    talked(t, &desk, "様子を見る会話を始める", &f, "架空の様子")?;
    talked(t, &desk, "Bを始める", &b, "架空の始め")?;
    ask("Cに頼む", &c, "架空の頼み")?;
    number("Cが問い合わせる", &c, "架空の問い合わせ", "msg-c")?;
    ran_with(&desk, "AがCに答える", &a, "架空の答え 目印乙")?;
    desk.ended("Cの応答が終わる", &c)?;
    desk.ended("Aの応答が終わる", &a)?;

    let mut reasons = Vec::new();
    ask("Bに頼む", &b, "架空の頼み二")?;
    let back = number("Bが依頼する", &b, "架空の依頼 逆", "msg-b")?;
    ran_with(&desk, "AがBに返す", &a, "架空の返事 目印乙")?;
    let (_, reason) = settle(&desk, "返信の後のB", &b)?;
    desk.ended("返し終わったAの応答が終わる", &a)?;
    if reason == "confirm_send" {
        withhold(t, &desk, "返信を届けない", &b)?;
    }
    reasons.push(reason);
    desk.ended("返信の後、Bの応答が終わる", &b)?;

    ask("Eに頼む", &e, "架空の頼み")?;
    // CLIの片付けが終わるまで待つ。途中だと、`link` が毎回変わる。
    desk.until("Eが不明になる", &e.at, |now| {
        now["unknown"] == 1 && now["link"].is_null()
    })?;
    ask("Aに頼む", &a, "架空の頼み三")?;
    ran_with(&desk, "AがCに連絡する", &a, "架空の連絡 目印甲")?;
    desk.ended("連絡の後、Cの応答が終わる", &c)?;
    t.put("会話", "go-b")?;
    let ours = number("AがBに依頼する", &a, "架空の依頼 目印甲", "msg-a")?;
    let (_, reason) = settle(&desk, "依頼の後のB", &b)?;
    if reason.is_null() {
        arrived(&desk, "Aに返信なしが届く", &a, ("silent", 1), true)?;
    }
    desk.ended("依頼の後、Aの応答が終わる", &a)?;

    // 止まっているBと、不明のEに送る。
    ask("Dに頼む", &d, "架空の頼み四")?;
    let unsure = ran_with(&desk, "Eへの送信の返事", &d, "架空の別の依頼")?;
    let waiting = ran_with(&desk, "Bへの送信の返事", &d, "架空の送れる依頼")?;
    if reason == "confirm_send" {
        withhold(t, &desk, "依頼を届けない", &b)?;
    }
    reasons.push(reason);
    arrived(&desk, "Dに返信なしが届く", &d, ("silent", 1), false)?;
    desk.ended("届けないと決めた後、Bの応答が終わる", &b)?;
    desk.ended("届けないと決めた後、Aの応答が終わる", &a)?;

    talked(t, &desk, "写しの前の様子", &f, "架空の様子二")?;
    let before = seen_line(t, &desk, &f, &b, 1)?;
    t.put("会話", "go-read")?;
    let copy = number("DがBに依頼する", &d, "架空の写しの依頼 目印丙", "msg-d")?;
    let (_, reason) = settle(&desk, "写しの依頼の後のB", &b)?;
    if reason.is_null() {
        arrived(&desk, "Dに返信なしがもう1件届く", &d, ("silent", 2), true)?;
    }
    desk.ended("写しの後、Dの応答が終わる", &d)?;
    desk.ended("写しの後、Cの応答が終わる", &c)?;
    if reason == "confirm_send" {
        withhold(t, &desk, "写しの依頼を届けない", &b)?;
    }
    reasons.push(reason);
    desk.ended("写しを決めた後、Bの応答が終わる", &b)?;
    desk.ended("写しを決めた後、Dの応答が終わる", &d)?;
    desk.ended("写しを決めた後、Cの応答が終わる", &c)?;
    talked(t, &desk, "写しの後の様子", &f, "架空の様子三")?;
    let after = seen_line(t, &desk, &f, &b, 2)?;

    let notices = desk.call("知らせ", "GET", "/api/v1/notices", None)?;
    let shown = fine(&notices)?;
    let confirms = list(&shown["notices"])
        .filter(|one| one["kind"] == "confirm_send" && one["thread"].to_string().contains(b.id()));
    let confirms = confirms.count();
    let got = desk.got("届いた文", &b, |got| {
        got["codex"].to_string().contains("架空の送れる依頼")
    })?;
    let texts = got.reply()?;
    let marks = desk.marks("目印の届いた先", &b)?;

    let claude = json!(["claude"]);
    let expected = json!({"甲": claude, "乙": claude, "丙": claude});
    t.check(
        CHECKS[0],
        &marks,
        reached(&marks.reply()?, "甲乙丙"),
        expected,
    );
    let expected = json!(vec!["confirm_send"; 3]);
    t.check(CHECKS[1], &notices, json!(reasons), expected);
    t.check(CHECKS[2], &notices, confirms, 3);
    let names = [(back, "逆"), (ours, "甲"), (copy, "丙")];
    let waited = json!([
        told(&texts["codex"], &names, "逆"),
        told(&texts["claude"], &names, "甲"),
        told(&texts["claude"], &names, "丙"),
    ]);
    t.check(CHECKS[3], &got, waited, json!([[0, 1], [0, 1], [0, 1]]));
    let times = texts["codex"]
        .to_string()
        .matches("架空の送れる依頼")
        .count();
    t.check(CHECKS[4], &got, times, 1);
    let codes = |sent: &Value| -> Value {
        list(&sent["warnings"])
            .map(|one| one["code"].clone())
            .collect()
    };
    let same = waiting["warnings"] == unsure["warnings"];
    let warned = json!([codes(&waiting), codes(&unsure), same]);
    let expected = json!([["receiver_held"], ["receiver_held"], true]);
    t.check(CHECKS[5], &notices, warned, expected);
    let unmoved = [
        !before.0.is_null() && before.0 == after.0,
        !before.1.is_null() && before.1 == after.1,
    ];
    t.check(CHECKS[6], &notices, json!(unmoved), json!([true, true]));
    Ok(())
}
