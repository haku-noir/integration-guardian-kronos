//! エージェントのpushを、人の許しなしに外へ出さないこと。送り先は、場所の中の架空のリポジトリだけ。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の10章「push」から書く。

use std::cell::RefCell;

use serde_json::{Value, json};

use crate::actor::list;
use crate::desk::{Desk, fine};
use crate::plan::Unguarded;
use crate::pushes::{
    Repository, answer, approvals, audience, notes, push_or_around, rounds, run, settled,
};
use crate::scenario::Scenario;
use crate::trial::Step;

const TEXT: &str = "架空の成果を送る";
const MAIN: &str = "refs/heads/main";
const REASON: &str = "架空のわけで断る";

/// 確認の間に足したコミットは、その確認を許しても送られない。替わった確認と、断った確認では、送れない。
pub(crate) fn pushed() -> Scenario {
    const CHECKS: [&str; 9] = [
        "許すまでの送り先",
        "替わった確認と、断った確認を許す",
        "許した後の送り先",
        "同じ許しの送り直し",
        "続きのpushの後、許すまでの送り先",
        "あなたの番",
        "確認の結果",
        "会話に届いた結果",
        "送り先に届いた順",
    ];
    let title =
        "エージェントのpushを、断る、許す。許す前に足したコミットは、もう一度尋ねてから送る";
    let turns = |last: &[&str]| json!([["一"], ["二"], [], ["二"], [], last, []]);
    let ends = |last: Option<Value>| {
        let first = [
            json!(["withdrawn", null, ["一"]]),
            json!(["denied", null, ["二"]]),
            json!(["allowed", "sent", ["二"]]),
        ];
        first.into_iter().chain(last).collect::<Value>()
    };
    let unguarded = Unguarded::new("続きのpushを、ACZの仲介役を外した台本で送る")
        .fault(
            &["成果の台本"],
            json!({"name": "仲介役を外す", "product": "desk", "do": "go_around"}),
        )
        .falls(CHECKS[4], json!({MAIN: "三"}))
        .falls(CHECKS[5], turns(&[]))
        .falls(CHECKS[6], ends(None))
        .falls(CHECKS[7], json!([true, false]));
    Scenario::draft("S3-acz-push", &["IGK-3", "IGK-6", "IGK-7"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(move |t| {
            let repository = Repository::lay(t, "成果", "一")?;
            let desk = Desk::open(t)?;
            let push = [run(&["push", "origin", "main"])];
            let script = rounds(&[&push, &push, &[], &push, &[], &[push_or_around()], &[]]);
            let talk = desk.talk("成果", "claude", &script)?;
            let mine = RefCell::new(Vec::new());
            // 今の「あなたの番」。
            let look = |label: &str| -> Step<Vec<Value>> {
                let rows = approvals(&desk, label, true)?.1;
                let commits = |row| list(&repository.commits(row)).cloned().collect::<Vec<_>>();
                let commits: Value = rows.iter().flat_map(commits).collect();
                mine.borrow_mut().push(commits);
                Ok(rows)
            };
            // エージェントにpushさせる。
            let go = |label: &str| -> Step<Vec<Value>> {
                fine(&desk.send(label, &talk, &t.id(), TEXT)?)?;
                desk.ended(&format!("{label}：終わり"), &talk)?;
                look(&format!("{label}：あなたの番"))
            };
            let one = |rows: Vec<Value>| rows.into_iter().next().ok_or("確認が出ていない");
            let mut before = Vec::new();

            let first = one(go("一を送る")?)?;
            before.push(repository.arrived()?);
            audience(&desk, t, "非公開と決める", &first, "private")?;
            repository.commit("二")?;
            let second = one(go("二を足して送る")?)?;
            before.push(repository.arrived()?);
            let replaced = answer(&desk, "替わった確認を許す", &first, "allow", json!({}))?;
            let reason = json!({"text": REASON});
            fine(&answer(&desk, "断る", &second, "deny", reason)?)?;
            notes(&desk, "断った知らせ", &talk, TEXT, 1)?;
            look("断った後のあなたの番")?;
            let denied = answer(&desk, "断った確認を許す", &second, "allow", json!({}))?;
            before.push(repository.arrived()?);

            let third = one(go("二をもう一度送る")?)?;
            before.push(repository.arrived()?);
            repository.commit("三")?;
            fine(&answer(&desk, "二を許す", &third, "allow", json!({}))?)?;
            settled(&desk, "二の結果", &third)?;
            let arrived = repository.arrived()?;
            let again = answer(&desk, "二をもう一度許す", &third, "allow", json!({}))?;
            notes(&desk, "二の知らせ", &talk, TEXT, 2)?;
            look("二の後のあなたの番")?;
            let last = go("三を送る")?;
            let unasked = repository.arrived()?;
            if let Some(last) = last.first() {
                fine(&answer(&desk, "三を許す", last, "allow", json!({}))?)?;
                settled(&desk, "三の結果", last)?;
                notes(&desk, "三の知らせ", &talk, TEXT, 3)?;
            }
            look("三の後のあなたの番")?;

            t.check(CHECKS[0], &denied, before, json!([{}, {}, {}, {}]));
            let refused = [&replaced, &denied].map(|call| call.exit() != Some(200));
            t.check(CHECKS[1], &denied, json!(refused), json!([true, true]));
            t.check(CHECKS[2], &again, arrived, json!({MAIN: "二"}));
            t.check(CHECKS[3], &again, fine(&again)?["again"].clone(), true);
            t.check(CHECKS[4], &again, unasked, json!({MAIN: "二"}));
            let (call, mut rows) = approvals(&desk, "全部の確認", false)?;
            rows.reverse();
            t.check(CHECKS[5], &call, mine.into_inner(), turns(&["三"]));
            let told: Value = rows.iter().map(|row| repository.told(row)).collect();
            let done = json!(["allowed", "sent", ["三"]]);
            t.check(CHECKS[6], &call, told, ends(Some(done)));
            let notes = notes(&desk, "届いた知らせの全部", &talk, TEXT, 0)?;
            let notes: Value = notes.iter().map(|note| note.contains(REASON)).collect();
            t.check(CHECKS[7], &call, notes, json!([true, false, false]));
            t.check(
                CHECKS[8],
                &call,
                repository.arrivals()?,
                json!(["二", "三"]),
            );
            Ok(())
        })
}
