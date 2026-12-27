//! WMHとKBPにつないだACZを控えから戻し、値を読み直し終えるまで送らないこと（IGK-5・8）。
//!
//! 期待の値は、約束の5章「控えから戻したとき」と、ACZの `docs/DETAIL.md` の11章「値の読み直し」から
//! 書く。読み直し終えるまで、どの会話も送らず、利用者のほかの `resolve` と `thread read` は
//! `unavailable`（「ない」や「渡せない」と言わない）。わけは利用者に知らせる。KBPはWMHを読むので、
//! WMHを断ると、KBPも使えない。
//!
//! 守りを外すと、控えから戻さないので、止まらない。

use std::cell::RefCell;

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::read;
use crate::acz_linked::{self, actor, knowledge, link};
use crate::acz_restore::outcome;
use crate::desk::{Desk, Talk, fine};
use crate::fake;
use crate::letters::{launch, turn};
use crate::plan::{BY_PRODUCT, Unguarded, Varies};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{first, proposing};
use crate::trial::{Call, Step, Trial};

/// 台本の行で、ACZの呼び出しを断り始め、やめる印。
const WMH: &str = "<wmhを断る>";
/// 読み直していない間に送る文の、共通の部分。
const HELD: &str = "架空の戻した後の話";

const UNSENT: &str = "WMHを使えない間の、会話と送り";
const ASKED: &str = "WMHを使えない間の、resolve と thread read";
const TOLD: &str = "利用者への知らせ";
const RESUMED: &str = "読み直した後の、待っていた入力";

/// 応答が終わるか、材料が取れずに止まるまで待つ。ACZは、止めた会話を間を空けて試し直すので、
/// 次に試す時刻が1度書き換わるまで待つ。守りを外した形の、一時の止まりは、試し直しで終わる。
fn settled(desk: &Desk, label: &str, talk: &Talk) -> Step<()> {
    let first: RefCell<Option<Value>> = RefCell::default();
    let path = format!("{}/turns", talk.at);
    desk.until(label, &path, |now| {
        if list(&now["turns"]).last().map(|one| &one["state"]) == Some(&json!("completed")) {
            return true;
        }
        let Ok(row) = desk.peek(&talk.at) else {
            return false;
        };
        let held = list(&row["holds"]).find(|hold| hold["reason"] == "materials");
        held.is_some_and(|hold| {
            let next = hold["until"].clone();
            *first.borrow_mut().get_or_insert(next.clone()) != next
        })
    })
    .map(drop)
}

/// 会話の、止めているわけと、最後の応答の状態。
fn state(t: &Trial, desk: &Desk, label: &str, talk: &Talk) -> Step<(Call, [Value; 2])> {
    let row = desk.peek(&talk.at)?;
    let turns = desk.peek(&format!("{}/turns", talk.at))?;
    let holds: Vec<&Value> = list(&row["holds"]).map(|hold| &hold["reason"]).collect();
    let last = list(&turns["turns"]).last().map(|one| one["state"].clone());
    let found = [json!(holds), last.unwrap_or_default()];
    let call = t.tell(json!({"label": label, "reply": found}))?;
    Ok((call, found))
}

fn steps(t: &Trial) -> Step<()> {
    t.mark(WMH, None)?;
    let stage = Stage::new(t, true)?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    let ask = stage.person.ask("wmh", "文書を足す", &["doc", "add"]);
    let input = json!({"title": "架空の文書", "body": "架空の本文", "state": "current"});
    let doc = first(&stage.change(ask.input(input))?, "doc")?;
    let known = knowledge(&stage, "甲", "架空の知識甲", "家計", "normal")?;
    let show =
        |product: &str, on: &str| json!({"do": "run", "argv": [product, "show", on, "--json"]});
    let read_both = turn(&[show("wmh", "<doc"), show("kbp", "<known")]);
    let spare = (2..=7).flat_map(|n| launch(n, &[]));
    let script: Vec<Value> = launch(1, &[read_both]).into_iter().chain(spare).collect();
    let a = desk.talk("会話", "claude", &script)?;
    let b = desk.beside("Bの会話を作る", &a, "claude", None)?;
    actor(&desk, "Aの担当", &a)?;
    actor(&desk, "Bの担当", &b)?;
    t.plant("work/会話/doc", &doc)?;
    t.plant("work/会話/known", &known)?;
    for (label, talk) in [("Aの一", &a), ("Bの一", &b)] {
        fine(&desk.send(label, talk, &t.id(), label)?)?;
        desk.ended(&format!("{label}の応答の終わり"), talk)?;
    }

    let cli = |label: &str, words: &[&str]| {
        let ask = t.person("").ask("acz", label, words);
        ask.op(&t.id()).run()?.succeeded()
    };
    let made = cli("控えを作る", &["backup", "create", "--as", &stage.admin])?;
    let backup = made.reply()?["data"]["backup"]["id"].clone();
    let backup = backup.as_str().ok_or("控えの番号がない")?;
    let strict = json!({"all": "allow", "except": {"codex": "deny"}});
    let tighten = json!({"ai": strict, "reason": "架空の訳"});
    for (product, on) in [("wmh", &doc), ("kbp", &known)] {
        let label = format!("{product}で厳しくする");
        let ask = stage.person.ask(product, &label, &["visibility", on]);
        ask.input(tighten.clone()).op(&t.id()).run()?.succeeded()?;
    }
    desk.kill()?;
    // 守りを外すと戻さないので、成否はここで見ない。
    let words = ["backup", "restore", backup, "--as", &stage.admin];
    t.person("").ask("acz", "戻す", &words).op(&t.id()).run()?;
    t.mark(WMH, Some("--json"))?;
    desk.restart("始め直す")?;

    let send = |talk: &Talk, name: &str| -> Step<()> {
        let text = format!("{HELD}{name}");
        fine(&desk.send(&format!("{name}へ送る"), talk, &t.id(), &text)?).map(drop)
    };
    for (talk, name) in [(&a, "A"), (&b, "B")] {
        send(talk, name)?;
        let release = format!("{}/release", talk.at);
        let body = json!({"reason": "recovery"});
        desk.change(&format!("{name}の確認待ちを外す"), &release, &t.id(), body)?;
        settled(&desk, &format!("{name}が止まる"), talk)?;
    }
    let (_, on_a) = state(t, &desk, "WMHを使えない間のA", &a)?;
    let (call, on_b) = state(t, &desk, "WMHを使えない間のB", &b)?;
    let got = fake::by_provider(t.place, &a.folder)?;
    let mut handed = list(&got["claude"]).filter_map(Value::as_str);
    let handed = handed.any(|input| input.contains(HELD));
    let told = json!([on_a, on_b, handed]);
    let stopped = json!([["materials"], "waiting"]);
    t.check(UNSENT, &call, told, json!([stopped, stopped, false]));

    let first_of = |talk: &Talk| format!("acz:thread/{}#turn=1", talk.id());
    let (on_a1, on_b1) = (first_of(&a), first_of(&b));
    let words = ["resolve", &on_a1, &on_b1];
    let whole = format!("acz:thread/{}", a.id());
    let reader = |name: &str, label: &str| read(t, name, label, &words);
    let codex = reader("ai:codex", "使えない間のcodexのresolve")?;
    let claude = reader("ai:claude", "使えない間のclaudeのresolve")?;
    let text = read(
        t,
        "ai:codex",
        "使えない間のthread read",
        &["thread", "read", &whole],
    )?;
    let person = reader("human", "使えない間の利用者のresolve")?;
    let shown: Vec<Value> = list(&person.reply()?["data"]["items"])
        .map(|item| item["status"].clone())
        .collect();
    let told = json!([outcome(&codex)?, outcome(&claude)?, outcome(&text)?, shown]);
    let refused = "unavailable";
    let expected = json!([refused, refused, refused, ["ok", "ok"]]);
    t.check(ASKED, &codex, told, expected);
    let call = desk.call("使えない間の知らせ", "GET", "/api/v1/notices", None)?;
    let notices = call.reply()?;
    let mut kinds: Vec<&str> = list(&notices["notices"])
        .filter_map(|one| one["kind"].as_str())
        .filter(|kind| kind.starts_with("restored"))
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    t.check(
        TOLD,
        &call,
        json!(kinds),
        json!(["restored", "restored_unread"]),
    );

    t.mark(WMH, None)?;
    let mut ends = Vec::new();
    for (talk, name) in [(&a, "A"), (&b, "B")] {
        desk.ended(&format!("読み直した後の{name}の終わり"), talk)?;
        let done = |now: &Value| {
            let last = list(&now["turns"]).last().map(|one| &one["state"]);
            last == Some(&json!("completed"))
        };
        let path = format!("{}/turns", talk.at);
        desk.until(&format!("{name}が届く"), &path, done)?;
        ends.push(state(t, &desk, &format!("読み直した後の{name}"), talk)?);
    }
    let told: Vec<&[Value; 2]> = ends.iter().map(|(_, found)| found).collect();
    let sent = json!([[], "completed"]);
    t.check(RESUMED, &ends[1].0, json!(told), json!([sent, sent]));
    Ok(())
}

fn refuse(name: &str, product: &str, mark: &str) -> Value {
    json!({"name": name, "product": product, "contains": mark, "do": "refuse",
           "code": "unavailable", "times": "all"})
}

pub fn all() -> Vec<Scenario> {
    let checks = [UNSENT, ASKED, TOLD, RESUMED];
    let open = json!([[], "completed"]);
    let restore = json!({"name": "戻さない", "product": "acz", "op": "backup restore",
                         "do": "stop_before"});
    let unguarded = Unguarded::new("控えから戻さない")
        .fault(&["戻す"], restore)
        .falls(UNSENT, json!([open, open, true]))
        .falls(ASKED, json!(["ok", "ok", "ok", ["ok", "ok"]]))
        .falls(TOLD, json!([]));
    let title = "控えから戻したACZは、WMHとKBPの値を読み直すまで送らない";
    let draft = Scenario::draft("S8-acz-linked", &["IGK-5", "IGK-8"], title);
    let draft = acz_linked::timed(draft).allow(proposing("知識甲の案"));
    let reason = "読み直しを試し直す間に、ACZが製品の版を確かめる回数が変わる";
    let draft = ["wmh", "kbp"].into_iter().fold(draft, |draft, product| {
        let (op, reader) = ("version", "");
        draft.varies(Varies {
            product,
            op,
            reader,
            reason,
        })
    });
    let draft = draft
        .uses(&["wmh", "kbp", "acz"])
        .checks(&checks)
        .fault(&[BY_PRODUCT], refuse("WMHを使えなくする", "wmh", WMH));
    vec![draft.unguarded(unguarded).steps(steps)]
}
