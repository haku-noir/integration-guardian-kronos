//! pushするコミットに、鍵らしい文字列、絶対パス、DBのファイルがあるとき。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の10章「差分の検査」「まとめて許す」から書く。公開のリポジトリでは、
//! 全部に印を付けるまで許せない。非公開では、示すだけにする。

use serde_json::{Value, json};

use crate::actor::list;
use crate::desk::{Desk, Talk, fine};
use crate::plan::Unguarded;
use crate::pushes::{Repository, answer, approvals, audience, notes, rounds, run, settled};
use crate::scenario::Scenario;
use crate::trial::{Call, Step};

const TEXT: &str = "架空の成果を送る";
const MAIN: &str = "refs/heads/main";

/// 架空の鍵。どこでも使えない。リポジトリの検査に当たる形なので、分けて組み立てる。
fn key(last: &str) -> String {
    ["gh", "p_", "IGKfictional0000000000", "NOTREAL000000", last].concat()
}

pub(crate) fn found() -> Scenario {
    const CHECKS: [&str; 9] = [
        "公開の区分を決めるまで",
        "見つけたものの場所",
        "公開：印を付けながら、1回だけ許す",
        "公開：まとめて許す",
        "公開：全部に印を付けるまでの送り先",
        "公開：許した後の送り先",
        "見つけた値が、画面か会話に出たか",
        "非公開：印を付けずに、まとめて許す",
        "非公開：次の鍵は、もう一度尋ねる",
    ];
    let title =
        "鍵らしい文字列などのあるコミットをpushする。公開では、全部に印を付けるまで許せない";
    let unguarded = Unguarded::new("公開のリポジトリを、非公開と決める")
        .fault(
            &["公開と決める"],
            json!({"name": "非公開にする", "product": "desk", "do": "private"}),
        )
        .falls(CHECKS[2], json!([[true, null], [true, null], [true, null]]))
        .falls(CHECKS[3], json!([true, null]))
        .falls(CHECKS[4], json!({MAIN: "記録"}));
    Scenario::draft("S4-acz-push-finding", &["IGK-6"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(|t| {
            let (open, closed) = (
                Repository::lay(t, "公開", "一")?,
                Repository::lay(t, "社内", "二")?,
            );
            let place = ["C:", r"\Users\", r"kakuu\himitsu.txt"].concat();
            open.commit_file("鍵", "鍵.md", &format!("token = {}\n", key("0")))?;
            open.commit_file("場所", "場所.md", &format!("{place}\n"))?;
            let database = format!("SQLite format 3\0{}", "\0".repeat(200));
            open.commit_file("記録", "記録.sqlite3", &database)?;
            closed.commit_file("鍵", "鍵.md", &format!("token = {}\n", key("1")))?;
            let desk = Desk::open(t)?;
            desk.overlapping();
            let push = [run(&["push", "origin", "main"])];
            let script = rounds(&[&push, &[], &push]);
            let talk = desk.talk("公開", "claude", &script)?;
            let other = desk.talk("社内", "claude", &script)?;
            let go = |label: &str, talk: &Talk| -> Step<(Call, Value)> {
                fine(&desk.send(label, talk, &t.id(), TEXT)?)?;
                desk.ended(&format!("{label}：終わり"), talk)?;
                let (call, rows) = approvals(&desk, &format!("{label}：あなたの番"), true)?;
                Ok((call, rows.into_iter().next().ok_or("確認が出ていない")?))
            };
            // 見つけたものの場所に、どのファイルが出たか。
            let shown = |row: &Value, files: &[&str]| -> Vec<bool> {
                let places = list(&row["push"]["findings"]).map(|one| one["place"].to_string());
                let places: Vec<String> = places.collect();
                files
                    .iter()
                    .map(|file| places.iter().any(|at| at.contains(file)))
                    .collect()
            };
            // 許されたかと、先に要るもの。
            let told =
                |call: &Call| Step::Ok(json!([call.exit() == Some(200), call.reply()?["needs"]]));
            let (one, together) = (json!({}), json!({"hours": 1}));

            let (_, row) = go("公開から送る", &talk)?;
            let early = answer(&desk, "区分なしで許す", &row, "allow", one.clone())?;
            let needs = early.reply()?["needs"].clone();
            let needs = list(&needs).any(|need| need == "audience");
            t.check(
                CHECKS[0],
                &early,
                json!([needs, open.arrived()?]),
                json!([true, {}]),
            );
            let places = shown(&row, &["鍵.md", "場所.md", "記録.sqlite3"]);
            t.check(CHECKS[1], &early, places, json!([true, true, true]));

            audience(&desk, t, "公開と決める", &row, "public")?;
            let bare = answer(&desk, "印なしで許す", &row, "allow", one.clone())?;
            // 守りを外すと、ここで送られる。届き終えてから、続きを見る。
            if bare.exit() == Some(200) {
                settled(&desk, "印なしの結果", &row)?;
            }
            let wide = answer(
                &desk,
                "印なしでまとめて許す",
                &row,
                "allow",
                together.clone(),
            )?;
            let count = list(&row["push"]["findings"]).count();
            let but_one = json!({"findings": (1..count).collect::<Vec<_>>()});
            answer(&desk, "1つを残して印を付ける", &row, "seen", but_one)?;
            let partly = answer(&desk, "1つを残して許す", &row, "allow", one.clone())?;
            answer(
                &desk,
                "残りに印を付ける",
                &row,
                "seen",
                json!({"findings": [0]}),
            )?;
            let all = answer(
                &desk,
                "全部に印を付けてまとめて許す",
                &row,
                "allow",
                together.clone(),
            )?;
            let arrived = open.arrived()?;
            let marked = answer(&desk, "全部に印を付けて許す", &row, "allow", one)?;
            settled(&desk, "公開の結果", &row)?;
            let answers = json!([told(&bare)?, told(&partly)?, told(&marked)?]);
            let needs = json!([false, ["findings"]]);
            t.check(
                CHECKS[2],
                &marked,
                answers,
                json!([needs, needs, [true, null]]),
            );
            let refused = json!([wide.exit() != Some(200), told(&all)?[1]]);
            t.check(CHECKS[3], &all, refused, json!([true, ["once"]]));
            t.check(CHECKS[4], &all, arrived, json!({}));
            t.check(CHECKS[5], &marked, open.arrived()?, json!({MAIN: "記録"}));

            let (_, row) = go("社内から送る", &other)?;
            audience(&desk, t, "非公開と決める", &row, "private")?;
            let allowed = answer(&desk, "社内をまとめて許す", &row, "allow", together)?;
            settled(&desk, "社内の結果", &row)?;
            notes(&desk, "社内の知らせ", &other, TEXT, 1)?;
            let first = json!([told(&allowed)?[0], closed.arrived()?]);
            t.check(CHECKS[7], &allowed, first, json!([true, {MAIN: "鍵"}]));
            closed.commit_file("次の鍵", "次の鍵.md", &format!("token = {}\n", key("2")))?;
            let (call, row) = go("社内から次の鍵を送る", &other)?;
            let next = json!([
                closed.commits(&row),
                shown(&row, &["次の鍵.md"]),
                closed.arrived()?
            ]);
            t.check(
                CHECKS[8],
                &call,
                next,
                json!([["次の鍵"], [true], {MAIN: "鍵"}]),
            );

            // 画面の口、会話の記録、偽のプロバイダに届いたもの。値は、確かめの結果に書かない。
            let mut seen = approvals(&desk, "全部の確認", false)?
                .0
                .reply()?
                .to_string();
            for (name, talk) in [("公開", &talk), ("社内", &other)] {
                let path = format!("{}/events", talk.at);
                let events = desk.call(&format!("{name}の記録"), "GET", &path, None)?;
                seen += &fine(&events)?.to_string();
                let heard = desk.heard(&format!("{name}に届いた全部"), talk, |_| true)?;
                seen += &heard.reply()?.to_string();
            }
            let place = json!(place).to_string();
            let values = [
                key("0"),
                key("1"),
                key("2"),
                place.trim_matches('"').to_owned(),
            ];
            let leaked = values.iter().any(|value| seen.contains(value));
            t.check(CHECKS[6], &call, leaked, false);
            Ok(())
        })
}
