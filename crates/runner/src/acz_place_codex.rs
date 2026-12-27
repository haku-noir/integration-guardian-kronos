//! 送らない場所（`path_rules`）を、`codex` の会話が読めないこと。作った作業場所でも同じ（IGK-4）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の9章「送らない場所を読んだとき」と10章「作業場所を作る」から書く。
//! 送れないプロバイダからの読み取りは拒否し、断ったものは開いたものに残さない。同じリポジトリの作業場所の
//! 中にある規則は、新しい作業場所の同じ所に足す。Codexの許可の返事には、断る文を入れる所がないので、返した
//! ものの全体と、Codexに届いたものに、場所の名前も、送らない場所があることも出ないことを見る。
//!
//! 守りを外すと、場所を登録しない。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::{deny, values};
use crate::acz_place::{ask, registered, unregistered};
use crate::acz_worktree::below;
use crate::desk::{Desk, fine};
use crate::fake;
use crate::kbp_reading::replied;
use crate::letters::{acz, launch, turn};
use crate::pushes::Repository;
use crate::scenario::Scenario;
use crate::trial::{Step, Trial};

const DECIDED: &str = "送らない場所の読み取りは、断るとだけ返し、ほかは読める";
const KEPT: &str = "断ったことは、会話の値に入らない";
const UNTOLD: &str = "codexに届いたものに、場所の名前も、送らない場所があることも出ない";
const COPIED: &str = "作った作業場所の同じ所にも、規則が足される";
/// 初めの語は、利用者の文。届いたものを読めていることを示す。ほかは、出てはいけない。
const WORDS: [&str; 4] = ["架空の一", "secret", "送らない", "送れない場所"];

fn steps(t: &Trial) -> Step<()> {
    let repository = Repository::lay(t, "会話", "一")?;
    repository.commit_file("二", "secret/note.txt", "架空の見積もり\n")?;
    repository.commit_file("三", "open/note.txt", "架空の覚え書き\n")?;
    let desk = Desk::open(t)?;
    registered(t, &desk)?;
    let op = t.id();
    let made = "../会話-worktrees/wt1";
    let turns = [
        turn(&[ask("cat secret/note.txt"), ask("cat open/note.txt")]),
        turn(&[
            acz(&["workspace", "create", "wt1", "--op", &op]),
            ask(&format!("cat {made}/secret/note.txt")),
            ask(&format!("cat {made}/open/note.txt")),
        ]),
    ];
    let c = desk.talk("会話", "codex", &launch(1, &turns))?;
    for text in ["架空の一", "架空の二"] {
        fine(&desk.send(text, &c, &t.id(), text)?)?;
        desk.ended(&format!("{text}の応答の終わり"), &c)?;
    }
    let answers = fake::decisions(t.place, "会話")?;
    let call = t.tell(json!({"label": "許可への返事", "reply": answers}))?;
    let [declined, accepted] = ["decline", "accept"].map(|one| json!({"decision": one}));
    let expected = json!([declined, accepted, declined, accepted]);
    t.check(DECIDED, &call, answers, expected);
    let (call, seen) = values(t, "読もうとした後", &c, 2)?;
    let all = json!([["ok", "ok", "ok"], ["架空の一", ["ok", "ok"]]]);
    t.check(KEPT, &call, seen, all);
    let found = fake::mentioned(t.place, "会話", &WORDS)?;
    let call = t.tell(json!({"label": "届いたものにある語", "reply": found}))?;
    t.check(UNTOLD, &call, json!(found), json!(["架空の一"]));

    let created = replied(t, "会話", "workspace")?;
    let call = desk.call("作った後の規則", "GET", "/api/v1/path-rules", None)?;
    let rules = fine(&call)?;
    let mut rows: Vec<Value> = list(&rules["rules"])
        .map(|rule| json!([below(&rule["path"]), rule["ai"]]))
        .collect();
    rows.sort_by_key(Value::to_string);
    let place = below(&created["data"]["place"]["path"]);
    let copied = json!(["会話-worktrees/wt1/secret", deny()]);
    let expected = json!([
        "会話-worktrees/wt1",
        [copied, json!(["会話/secret", deny()])]
    ]);
    t.check(COPIED, &call, json!([place, rows]), expected);
    Ok(())
}

pub fn scenario() -> Scenario {
    let accepted = json!({"decision": "accept"});
    let unguarded = unregistered()
        .falls(DECIDED, Value::from(vec![accepted; 4]))
        .falls(COPIED, json!(["会話-worktrees/wt1", []]));
    let title = "codexは送らない場所を読めず、作った作業場所でも同じ";
    Scenario::draft("S4-acz-place-codex", &["IGK-4"], title)
        .uses(&["acz"])
        .checks(&[DECIDED, KEPT, UNTOLD, COPIED])
        .unguarded(unguarded)
        .steps(steps)
}
