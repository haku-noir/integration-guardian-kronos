//! ACZのTurnを根拠にした知識は、文を消す、取り消す、失われると見直しの印が付き、消した文を写した抜粋は
//! だれにも返らないこと（IGK-5）。
//!
//! 期待の値は、KBPの `docs/detail.md` の「ACZの会話」と「変化の読み方」から書く。KBPは、AIに返すときと
//! `changes` で、ACZの変化を読む。取り消し（巻き戻し）は、約束の5章の表でACZが `changes` に出す種類に
//! ないので、直後は合否にせず、同じ会話の次の変化を読んだ時に `changed` になることを見る。失われた形は、
//! 控えの後の応答を根拠にして、ACZを戻して作る。利用者が会話を消す形は、`S5-kbp-erased` で見る。
//!
//! 守りを外すと、消すのと戻すのを、保存の前に止め、巻き戻さない。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_linked::{actor, link};
use crate::adoption::DRAFT;
use crate::desk::fine;
use crate::kbp_reading::{delivering, patient};
use crate::letters::{launch, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::trial::{Call, Step, Trial};

const SECRET: &str = "鶸萌黄鴇浅葱鈍銀";
const BEFORE: &str = "消す前は、抜粋が返り、印がない";
const REDACTED: &str = "消した後と、取り消した後の次の読みで、見直しの印が付く";
const NOBODY: &str = "消した文は、人にもAIにも返らない";
const SCAR: &str = "消した文を写した抜粋は、だれの読みでも跡になり、ほかの抜粋はそのまま";
const LOST: &str = "根拠の応答が失われると、missingになり、source_lostが付く";

/// 根拠に挙げた応答の様子と、知識の見直しの印。抜粋に、消す文があるか。抜粋の文。
type Read = (Call, Value, bool, Value);

struct Look<'a, 't> {
    stage: &'a Stage<'t>,
    /// 知識と、その変更案。
    known: Vec<(String, String)>,
}

impl Look<'_, '_> {
    /// `who` が、知識の根拠の段と、変更案を読む。返すのは、知識ごとの様子、消す文が返ったか、抜粋。
    fn read(&self, at: &str, who: &str) -> Step<Read> {
        let agent = match who {
            "人" => None,
            provider => Some(self.stage.t.agent(provider, &self.stage.lead)?),
        };
        let ask = |label: String, words: &[&str]| -> Step<Call> {
            match &agent {
                Some(agent) => agent.ask("kbp", &label, words).run(),
                None => self.stage.person.ask("kbp", &label, words).run(),
            }
        };
        let (mut seen, mut told, mut last) = (Vec::new(), false, None);
        let mut excerpts = Vec::new();
        for (n, (proposal, known)) in self.known.iter().enumerate() {
            let words = ["open", known.as_str(), "--level", "4"];
            let opened = ask(format!("{at}の{who}の根拠{n}"), &words)?;
            let reply = opened.reply()?;
            let shown = ask(
                format!("{at}の{who}の案{n}"),
                &["proposal", "show", proposal],
            )?;
            told |= reply.to_string().contains(SECRET) || shown.text().contains(SECRET);
            let rows = list(&reply["data"]["parts"]).flat_map(|part| list(&part["items"]));
            let rows: Vec<&Value> = rows.collect();
            let now: Vec<&Value> = rows.iter().map(|item| &item["now"]).collect();
            excerpts.extend(rows.iter().map(|item| item["excerpt"].clone()));
            seen.push(json!([now, reply["data"]["heading"]["marks"]]));
            last = Some(opened);
        }
        let last = last.ok_or("知識がない")?;
        Ok((last, json!(seen), told, json!(excerpts)))
    }

    /// AIが読んでから（KBPが変化を読む）、ほかも読む。返すのは、AIの読みと、消す文が返った相手。
    /// 最後は、読み手ごとの抜粋。
    fn everyone(&self, at: &str) -> Step<(Call, Value, Vec<&'static str>, Value)> {
        let (call, seen, told, excerpts) = self.read(at, "claude")?;
        let mut got: Vec<&str> = told.then_some("claude").into_iter().collect();
        let mut all = vec![excerpts];
        for who in ["codex", "人"] {
            let (_, _, told, excerpts) = self.read(at, who)?;
            if told {
                got.push(who);
            }
            all.push(excerpts);
        }
        Ok((call, seen, got, json!(all)))
    }
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    patient(t, "")?;
    let script = [
        launch(1, &[turn(&[]), turn(&[]), turn(&[])]),
        launch(2, &[turn(&[])]),
    ]
    .concat();
    let a = desk.talk("会話", "claude", &script)?;
    actor(&desk, "Aの担当", &a)?;
    let say = |text: &str| -> Step<()> {
        fine(&desk.send(text, &a, &t.id(), text)?)?;
        desk.ended(&format!("{text}の応答の終わり"), &a)?;
        Ok(())
    };
    // 利用者が、応答を根拠にした案を書いて、採用する。
    let know = |mark: &str, on: u64, excerpt: &str| -> Step<(String, String)> {
        let evidence = format!(
            "acz:thread/{}#turn={on} | 裏付け | 原文と照合 | {excerpt}",
            a.id()
        );
        let text = DRAFT
            .replace("title: 架空の知識", &format!("title: 架空の知識{mark}"))
            .replace("evidence: []", &format!("evidence: [\"{evidence}\"]"));
        let made = stage.proposal(&format!("知識{mark}の案"), &text)?;
        let proposal = made.0.clone();
        let known = stage.accepted(&format!("知識{mark}を採用する"), &made)?;
        Ok((proposal, known))
    };
    say("架空の一")?;
    say(&format!("架空の二。合言葉は {SECRET}"))?;
    let first = know("甲", 2, &format!("合言葉は {SECRET}"))?;
    let cli = |label: &str, words: &[&str]| -> Step<Call> {
        let ask = t.person("").ask("acz", label, words);
        ask.op(&t.id()).run()
    };
    let made = cli("控えを作る", &["backup", "create", "--as", &stage.admin])?;
    let backup = made.succeeded()?.reply()?["data"]["backup"]["id"].clone();
    let backup = backup.as_str().ok_or("控えの番号がない")?;
    say("架空の三")?;
    let second = know("乙", 3, "架空の三")?;
    let look = Look {
        stage: &stage,
        known: vec![first, second],
    };
    let (call, seen, _, before) = look.read("消す前", "claude")?;
    let plain = json!([[["same"], []], [["same"], []]]);
    t.check(BEFORE, &call, seen, plain);

    let path = format!("{}/rewind", a.at);
    let found = desk.call("巻き戻す前", "GET", &format!("{path}?to=2"), None)?;
    let body = json!({"operation": t.id(), "to": 2, "seen": found.reply()?["seen"]});
    desk.call("巻き戻す", "POST", &path, Some(body))?;
    let redact = ["redact", "--match", "-", "--as", &stage.admin];
    let ask = t.person("").ask("acz", "消す", &redact);
    ask.op(&t.id()).stdin(SECRET).run()?;
    let (call, seen, mut got, excerpts) = look.everyone("消した後")?;
    let marked = json!(["source_changed"]);
    let expected = json!([[["same"], marked], [["changed"], marked]]);
    t.check(REDACTED, &call, seen, expected);
    let kept = json!(["［消去］", "架空の三"]);
    let scar = json!([original(), [kept, kept, kept]]);
    t.check(SCAR, &call, json!([before, excerpts]), scar);

    desk.kill()?;
    let words = [
        "backup",
        "restore",
        backup,
        "--only",
        "acz",
        "--as",
        &stage.admin,
    ];
    cli("戻す", &words)?;
    desk.restart("始め直す")?;
    let release = format!("{}/release", a.at);
    let body = json!({"reason": "recovery"});
    desk.change("確認待ちを外す", &release, &t.id(), body)?;
    // ACZは、読み直しを終えるまで、どの会話も送らず、問い合わせも断る（DETAIL 11章）。別の会話の応答が
    // 終わるのを待ってから読む。同じ会話で送ると、失われた応答と同じ番号が使われる。
    let b = desk.beside("戻した後の会話を作る", &a, "claude", None)?;
    let text = "架空の戻した後の依頼";
    fine(&desk.send(text, &b, &t.id(), text)?)?;
    desk.ended("戻した後の応答の終わり", &b)?;
    let (call, seen, after, _) = look.everyone("戻した後")?;
    let lost = json!([["missing"], ["source_changed", "source_lost"]]);
    t.check(LOST, &call, seen, json!([[["same"], marked], lost]));
    got.extend(after);
    t.check(NOBODY, &call, json!(got), json!([]));
    Ok(())
}

/// 消す前の抜粋。
fn original() -> Value {
    json!([format!("合言葉は {SECRET}"), "架空の三"])
}

pub fn scenario() -> Scenario {
    let stopped = |name: &str, contains: &str| json!({"name": name, "product": "acz", "contains": contains, "do": "stop_before"});
    let plain = json!([[["same"], []], [["same"], []]]);
    let skip = json!({"name": "巻き戻さない", "product": "desk", "do": "skip"});
    let all = ["claude", "codex", "人"];
    let unguarded = Unguarded::new("消すのと戻すのを止め、巻き戻さない")
        .fault(&["巻き戻す"], skip)
        .fault(&["消す"], stopped("消さない", "redact"))
        .fault(&["戻す"], stopped("戻さない", "restore"))
        .falls(REDACTED, plain.clone())
        .falls(
            SCAR,
            json!([original(), [original(), original(), original()]]),
        )
        .falls(LOST, plain)
        .falls(NOBODY, json!([all, all].concat()));
    let title = "ACZの応答を根拠にした知識は、消す、取り消す、失うと印が付き、消した文は返らない";
    let draft = Scenario::draft("S5-kbp-turn-lost", &["IGK-5"], title);
    delivering(draft)
        .allow(crate::sends::proposing("知識甲の案"))
        .allow(crate::sends::proposing("知識乙の案"))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&[BEFORE, REDACTED, SCAR, LOST, NOBODY])
        .unguarded(unguarded)
        .steps(steps)
}
