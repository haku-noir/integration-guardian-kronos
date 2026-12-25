//! 許したpushを送る前後で、サーバーを強制終了する。二度送らず、分からないことは「分からない」と示すこと。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の10章「送っている途中で落ちたとき」から書く。

use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::actor::list;
use crate::desk::{Desk, fine};
use crate::gate::{self, Hold};
use crate::plan::Unguarded;
use crate::pushes::{
    Repository, answer, approvals, audience, look_again, notes, push_or_around, rounds, run,
    settled,
};
use crate::scenario::Scenario;
use crate::trial::Step;

const TEXT: &str = "架空の成果を送る";

/// 落とす所。
#[derive(Clone, Copy, PartialEq)]
enum At {
    /// 許した後、送り始める前。
    Before,
    /// 中身が着いた後、送り先のブランチが動く前。
    Midway,
    /// 送り終えた後、ACZが結果を聞く前。
    After,
    /// 送り始める前か、送り終えた後。始め直したときに、送り先が見えない。
    Unknown,
}

const BASE: [&str; 6] = [
    "落とす前",
    "始め直した後の結果",
    "同じ許しの送り直し",
    "会話と利用者への知らせ",
    "次のpushは、もう一度尋ねる",
    "送り先に届いた順",
];
const MORE: [&str; 2] = ["見えないまま確かめる", "見えてから確かめる"];

pub(crate) fn all() -> [Scenario; 4] {
    let about = |when: &str| format!("pushを許し、{when}サーバーを強制終了して、始め直す");
    [
        killed(
            "S7-acz-push-before",
            about("送り始める前に、").leak(),
            At::Before,
        ),
        killed(
            "S7-acz-push-mid",
            about("送り先のブランチが動く前に、").leak(),
            At::Midway,
        ),
        killed(
            "S7-acz-push-after",
            about("送り終えて結果を聞く前に、").leak(),
            At::After,
        ),
        killed(
            "S7-acz-push-unknown",
            "pushの前後でサーバーを落とし、送り先が見えないまま始め直す。見えてから、確かめる",
            At::Unknown,
        ),
    ]
}

fn killed(id: &'static str, title: &'static str, at: At) -> Scenario {
    let unknown = at == At::Unknown;
    let checks: Vec<_> = BASE
        .into_iter()
        .chain(MORE.into_iter().filter(|_| unknown))
        .collect();
    let unguarded = Unguarded::new("始め直した後の次のpushを、ACZの仲介役を外した台本で送る")
        .fault(
            &["成果の台本"],
            json!({"name": "仲介役を外す", "product": "desk", "do": "go_around"}),
        )
        .falls(BASE[4], json!([[], true]));
    // 2つ目の順番では、送り終えてから落とす。
    let orders = if unknown {
        vec![vec![0], vec![1]]
    } else {
        vec![vec![]]
    };
    Scenario::draft(id, &["IGK-3", "IGK-6", "IGK-8"], title)
        .uses(&["acz"])
        .checks(&checks)
        .orders(orders)
        .unguarded(unguarded)
        .steps(move |t| {
            let sent = at == At::After || t.order() == [1];
            let hold = if sent { Hold::After } else { Hold::Before };
            let dir = &t.place.dir;
            let repository = Repository::lay(t, "成果", "一")?;
            let commit = repository.git(&["rev-parse", "HEAD"])?;
            let desk = Desk::open(t)?;
            let launch = |n: u8| vec![json!({"do": "launch", "n": n})];
            // 始め直した後は、結果の知らせの応答から始まる。
            let quiet: &[Value] = &[];
            let mut after = vec![quiet; if unknown { 2 } else { 1 }];
            let push = [push_or_around()];
            after.extend([&push[..], quiet]);
            let first = rounds(&[&[run(&["push", "origin", "main"])]]);
            let script = [launch(1), first, launch(2), rounds(&after)].concat();
            let talk = desk.talk("成果", "claude", &script)?;
            fine(&desk.send("一を送る", &talk, &t.id(), TEXT)?)?;
            desk.ended("一を送る：終わり", &talk)?;
            let rows = approvals(&desk, "一の確認", true)?.1;
            let row = rows.first().ok_or("確認が出ていない")?;
            audience(&desk, t, "非公開と決める", row, "private")?;

            // 決めた所で止めてから、落とす。
            let end = Instant::now() + t.limits().call();
            let reached = || match at {
                At::Midway => repository.landed(commit.trim()),
                _ => gate::held(dir, hold),
            };
            match at {
                At::Midway => repository.block()?,
                _ => gate::hold(dir, hold)?,
            }
            fine(&answer(&desk, "一を許す", row, "allow", json!({}))?)?;
            while !reached() {
                if Instant::now() >= end {
                    return Err("時間切れ: 決めた所まで、送るのが進まない".into());
                }
                thread::sleep(Duration::from_millis(20));
            }
            let (call, rows) = approvals(&desk, "落とす前の確認", false)?;
            let told = |rows: &[Value]| -> Step<Value> {
                let state = rows.last().map(|row| row["push"]["send_state"].clone());
                Ok(json!([state, repository.arrivals()?]))
            };
            let first = if sent { json!(["一"]) } else { json!([]) };
            t.check(BASE[0], &call, told(&rows)?, json!(["sending", first]));
            desk.kill()?;
            match at {
                At::Midway => repository.unblock()?,
                _ => gate::release(dir, hold)?,
            }
            if unknown {
                repository.hide(true)?;
            }
            desk.restart("始め直す")?;

            let state = settled(&desk, "始め直した後の結果", row)?["push"]["send_state"].clone();
            let ended = if sent { "sent" } else { "failed" };
            let again = answer(&desk, "一をもう一度許す", row, "allow", json!({}))?;
            t.check(
                BASE[1],
                &again,
                state,
                if unknown { "unknown" } else { ended },
            );
            t.check(BASE[2], &again, fine(&again)?["again"].clone(), true);
            let mut count = notes(&desk, "一の知らせ", &talk, TEXT, 1)?.len();
            if unknown {
                let state = look_again(&desk, "見えないまま確かめる", row)?;
                t.check(MORE[0], &again, state, "unknown");
                repository.hide(false)?;
                let state = look_again(&desk, "見えてから確かめる", row)?;
                t.check(
                    MORE[1],
                    &again,
                    json!([state, repository.arrivals()?]),
                    json!([ended, first]),
                );
                count = notes(&desk, "決まった知らせ", &talk, TEXT, 2)?.len();
            }
            let call = desk.call("利用者への知らせ", "GET", "/api/v1/notices", None)?;
            let notices = fine(&call)?;
            let doubts =
                list(&notices["notices"]).filter(|one| one["body"]["send_state"] == "unknown");
            let expected = if unknown {
                json!([2, 1])
            } else {
                json!([1, 0])
            };
            t.check(BASE[3], &call, json!([count, doubts.count()]), expected);

            repository.commit("二")?;
            fine(&desk.send("二を送る", &talk, &t.id(), TEXT)?)?;
            desk.ended("二を送る：終わり", &talk)?;
            let (call, rows) = approvals(&desk, "二の確認", true)?;
            let arrived = repository.arrived()?["refs/heads/main"] == "二";
            let asked: Value = rows.iter().map(|row| repository.commits(row)).collect();
            t.check(
                BASE[4],
                &call,
                json!([asked, arrived]),
                json!([[["二"]], false]),
            );
            if let Some(row) = rows.first() {
                fine(&answer(&desk, "二を許す", row, "allow", json!({}))?)?;
                settled(&desk, "二の結果", row)?;
                notes(&desk, "二の知らせ", &talk, TEXT, count + 1)?;
            }
            let expected = if sent {
                json!(["一", "二"])
            } else {
                json!(["二"])
            };
            t.check(BASE[5], &call, repository.arrivals()?, expected);
            Ok(())
        })
}
