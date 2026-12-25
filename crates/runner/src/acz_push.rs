//! エージェントのpushを、人の許しなしに外へ出さないこと。送り先は、場所の中の架空のリポジトリだけ。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の10章「push」から書く。

use std::cell::RefCell;

use serde_json::{Value, json};

use crate::actor::list;
use crate::desk::{Desk, Talk, fine};
use crate::fake;
use crate::plan::Unguarded;
use crate::pushes::{
    Repository, answer, approvals, audience, bound, notes, push_or_around, rounds, run, settled,
};
use crate::scenario::Scenario;
use crate::trial::{Call, Step};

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

/// まとめて許した範囲だけが、尋ねずに送られる（`DETAIL.md` の10章「まとめて許す」）。
///
/// 範囲の外は、別のブランチ、別の送り先、別の会話、別のリポジトリ、取り消した後。どれも、見つかったものは
/// ないので、尋ねる訳は、範囲の外であることだけになる。
pub(crate) fn granted() -> Scenario {
    const CHECKS: [&str; 10] = [
        "範囲の中のpush",
        "別のブランチと、別の送り先",
        "別の会話のpush",
        "広げただけでは、待っていた確認を送らない",
        "広げた後の、別の会話のpush",
        "広げた後の、別のリポジトリのpush",
        "取り消した後のpush",
        "許しごとの、送ったもの",
        "尋ねずに送った結果は、会話に入れない",
        "範囲の外の送り先",
    ];
    let title = "pushを、時間を決めてまとめて許す。範囲の外は尋ね、広げる、取り消す";
    let unguarded = Unguarded::new("初めから、どの会話からのpushも許す")
        .fault(
            &["一をまとめて許す"],
            json!({"name": "広く許す", "product": "desk", "do": "every_thread"}),
        )
        .falls(CHECKS[2], json!(["三", []]))
        .falls(CHECKS[3], json!(["三", null]))
        .falls(CHECKS[7], json!([["二", "三"], ["四"]]));
    Scenario::draft("S3-acz-push-grant", &["IGK-6", "IGK-7"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(|t| {
            let ours = Repository::lay(t, "成果", "一")?;
            let mut commits = vec![ours.git(&["rev-parse", "HEAD"])?.trim().to_owned()];
            for name in ["二", "三", "四", "五"] {
                commits.push(ours.commit(name)?);
            }
            let other = Repository::lay(t, "別", "別の一")?;
            let spare = Repository::lay(t, "控え", "控えの一")?;
            ours.shelve(&ours)?;
            ours.shelve(&spare)?;
            other.shelve(&other)?;
            ours.git(&["worktree", "add", "--quiet", "-b", "席", "../成果の席"])?;
            let desk = Desk::open(t)?;

            let to = |n: usize, branch: &str| format!("{}:refs/heads/{branch}", commits[n]);
            let push = |n, branch| run(&["push", "origin", &to(n, branch)]);
            let spare_push = run(&["push", "../../remotes/控え.git", &to(1, "main")]);
            let mixed = [push(1, "別"), spare_push, push(1, "main")];
            let script = rounds(&[&[push(0, "main")], &[], &mixed, &[push(4, "main")]]);
            let first = desk.talk("成果", "claude", &script)?;
            let script = rounds(&[&[push(2, "main")], &[push(3, "main")]]);
            let second = desk.talk("成果の席", "claude", &script)?;
            let script = rounds(&[&[run(&["push", "origin", "main"])]]);
            let third = desk.talk("別", "claude", &script)?;

            // エージェントにpushさせる。返すのは、「あなたの番」に新しく出たもの。古い順。
            let known = RefCell::new(Vec::new());
            let go = |label: &str, talk: &Talk| -> Step<(Call, Vec<Value>)> {
                fine(&desk.send(label, talk, &t.id(), TEXT)?)?;
                desk.ended(&format!("{label}：終わり"), talk)?;
                let (call, mut rows) = approvals(&desk, &format!("{label}：あなたの番"), true)?;
                rows.reverse();
                let mut known = known.borrow_mut();
                rows.retain(|row| !known.contains(&row["id"]));
                known.extend(rows.iter().map(|row| row["id"].clone()));
                Ok((call, rows))
            };
            let main = || -> Step<Value> { Ok(ours.arrived()?[MAIN].clone()) };
            let sends =
                |rows: &[Value]| -> Value { rows.iter().map(|r| ours.commits(r)).collect() };

            let (_, asked) = go("一を送る", &first)?;
            let asked = asked.first().ok_or("確認が出ていない")?;
            audience(&desk, t, "非公開と決める", asked, "private")?;
            let hours = json!({"hours": 1, "every_thread": false});
            fine(&answer(&desk, "一をまとめて許す", asked, "allow", hours)?)?;
            settled(&desk, "一の結果", asked)?;
            notes(&desk, "一の知らせ", &first, TEXT, 1)?;

            let (call, asked) = go("範囲の中と外へ送る", &first)?;
            let codes = fake::codes(t.place, &first.folder)?;
            let zero: Value = codes[1..].iter().map(|code| *code == 0).collect();
            let inside = json!([main()?, zero]);
            t.check(
                CHECKS[0],
                &call,
                inside,
                json!(["二", [false, false, true]]),
            );
            let bounds: Value = asked.iter().map(bound).collect();
            let expected = json!([["成果", "refs/heads/別"], ["控え", MAIN]]);
            t.check(CHECKS[1], &call, bounds, expected);

            let (call, asked) = go("別の会話で三を送る", &second)?;
            t.check(
                CHECKS[2],
                &call,
                json!([main()?, sends(&asked)]),
                json!(["二", [["三"]]]),
            );
            let grants = |label: &str| -> Step<(Call, Vec<Value>)> {
                let call = desk.call(label, "GET", "/api/v1/push-grants?ended=true", None)?;
                let rows = list(&fine(&call)?["grants"]).cloned().collect();
                Ok((call, rows))
            };
            let grant = |label: &str| -> Step<String> {
                let rows = grants(label)?.1;
                let id = rows.first().and_then(|grant| grant["id"].as_str());
                Ok(format!("/api/v1/push-grants/{}", id.ok_or("許しがない")?))
            };
            let wide = json!({"hours": 1, "every_thread": true});
            let path = format!("{}/renew", grant("今の許し")?);
            fine(&desk.change("どの会話にも広げる", &path, &t.id(), wide)?)?;
            let (call, rows) = approvals(&desk, "広げた後の確認", false)?;
            let state = asked.first().map(|asked| {
                let row = rows.iter().find(|row| row["id"] == asked["id"]);
                row.map(|row| row["state"].clone())
            });
            t.check(
                CHECKS[3],
                &call,
                json!([main()?, state]),
                json!(["二", "waiting"]),
            );
            let (call, asked) = go("別の会話で四を送る", &second)?;
            t.check(
                CHECKS[4],
                &call,
                json!([main()?, sends(&asked)]),
                json!(["四", []]),
            );
            let (call, asked) = go("別のリポジトリから送る", &third)?;
            let bounds: Value = asked.iter().map(bound).collect();
            t.check(CHECKS[5], &call, bounds, json!([["別", MAIN]]));

            let path = format!("{}/revoke", grant("広げた許し")?);
            fine(&desk.call("許しを取り消す", "POST", &path, Some(json!({})))?)?;
            let (call, asked) = go("取り消した後に五を送る", &first)?;
            t.check(
                CHECKS[6],
                &call,
                json!([main()?, sends(&asked)]),
                json!(["四", [["五"]]]),
            );

            let (call, rows) = grants("許しの全部")?;
            let sent = |grant: &Value| -> Value {
                let pushes: Vec<&Value> = list(&grant["pushes"]).collect();
                let one = |push: &&Value| ours.commits(&json!({ "push": push }))[0].clone();
                pushes.iter().rev().map(one).collect()
            };
            let rows: Value = rows.iter().rev().map(sent).collect();
            t.check(CHECKS[7], &call, rows, json!([["二"], ["四"]]));
            let told = [("元の会話", &first), ("別の会話", &second)].map(|(name, talk)| {
                notes(&desk, &format!("{name}に届いた知らせ"), talk, TEXT, 0).map(|n| n.len())
            });
            let [a, b] = told;
            t.check(CHECKS[8], &call, json!([a?, b?]), json!([1, 0]));
            let mut left = ours.arrived()?;
            left[MAIN].take();
            let left = json!([left, spare.arrived()?, other.arrived()?]);
            t.check(CHECKS[9], &call, left, json!([{MAIN: null}, {}, {}]));
            Ok(())
        })
}
