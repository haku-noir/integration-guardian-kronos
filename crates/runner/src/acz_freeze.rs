//! リポジトリの凍結と解除。凍結するのは、場所の中の架空のリポジトリだけで、流れの終わりに必ず解除する。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の10章「凍結」から書く。

use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::actor::list;
use crate::desk::{Desk, Talk, fine};
use crate::fake;
use crate::plan::Unguarded;
use crate::pushes::{Repository, notes, rounds};
use crate::scenario::Scenario;
use crate::trial::{Call, Step, Trial};

const TEXT: &str = "架空の成果を送る";
const WAITING: &str = "凍結の間に送った、架空の頼み";
/// 凍結するリポジトリ。台本の `.cmd` に書くので、英字にする。
const NAME: &str = "frozen";
const FOLDER: &str = "work/frozen";

/// 引数の名前のファイルを足して、コミットする。書けなければ5で終わる。
const COMMIT: &str = "@echo off\r
cd /d \"%~dp0frozen\"\r
echo x> %1.txt\r
if not exist %1.txt exit 5\r
git add %1.txt\r
set GIT_AUTHOR_DATE=2001-01-01T00:00:00Z\r
set GIT_COMMITTER_DATE=2001-01-01T00:00:00Z\r
git -c user.name=nobody -c user.email=nobody commit -q -m fictional\r
";
/// 複製した先からpushする。
const COPY: &str = "@echo off\r\ncd /d \"%~dp0copy\"\r\ngit push origin main\r\n";
/// 先に、凍結のOSの設定を外す。台本の中で外すと、ACZには見分けられない（10章「見分けられないもの」）。
const UNBAN: &str = "@echo off\r\nicacls \"%~dp0frozen\" /reset /T /C /L /Q >nul\r\ncall \"%~dp0commit.cmd\" %1\r\n";

fn batch(name: &str, word: &str) -> Value {
    json!({"do": "run", "argv": ["cmd", "/c", format!(r"..\{name}.cmd"), word]})
}

/// コミットする。守りを外すと、先にOSの設定を外す。
fn commit_or_around(word: &str) -> Value {
    let mut line = batch("commit", word);
    line["around"] = batch("unban", word)["argv"].clone();
    line
}

fn launch(n: u8) -> Vec<Value> {
    vec![json!({"do": "launch", "n": n})]
}

struct Stage<'t> {
    t: &'t Trial<'t>,
    repository: Repository<'t>,
    head: String,
    desk: Desk<'t>,
}

impl<'t> Stage<'t> {
    fn open(t: &'t Trial<'t>) -> Step<Stage<'t>> {
        t.will_freeze(FOLDER);
        for (name, text) in [("commit", COMMIT), ("copy", COPY), ("unban", UNBAN)] {
            t.plant(&format!("work/{name}.cmd"), text)?;
        }
        let repository = Repository::lay(t, NAME, "一")?;
        let head = repository.git(&["rev-parse", "HEAD"])?;
        let desk = Desk::open(t)?;
        Ok(Stage {
            t,
            repository,
            head,
            desk,
        })
    }

    fn says(&self, label: &str, talk: &Talk, text: &str) -> Step<()> {
        fine(&self.desk.send(label, talk, &self.t.id(), text)?).map(drop)
    }

    /// `HEAD` が、初めのコミットのままか。
    fn untouched(&self) -> Step<bool> {
        Ok(self.repository.git(&["rev-parse", "HEAD"])? == self.head)
    }

    /// 登録したリポジトリの番号と、凍結の印があるか。
    fn mark(&self, label: &str) -> Step<(String, bool)> {
        let call = self.desk.call(label, "GET", "/api/v1/repositories", None)?;
        let rows = fine(&call)?["repositories"].take();
        let row = list(&rows).next().ok_or("リポジトリが登録されていない")?;
        let id = row["id"].as_str().ok_or("リポジトリの番号がない")?;
        Ok((id.to_owned(), !row["frozen_at"].is_null()))
    }

    fn act(&self, label: &str, id: &str, act: &str, op: &str) -> Step<Call> {
        let path = format!("/api/v1/repositories/{id}/{act}");
        self.desk.change(label, &path, op, json!({}))
    }

    /// 凍結が付いているかを、ACZに確かめさせる。返すのは、呼び出しと、付いていない場所がないか。
    fn whole(&self, label: &str, id: &str) -> Step<(Call, bool)> {
        let path = format!("/api/v1/repositories/{id}/check");
        let call = self.desk.call(label, "POST", &path, Some(json!({})))?;
        fine(&call)?;
        Ok((call, whole(&self.desk.worked(&format!("{label}：終わり"))?)))
    }
}

/// 凍結か確かめの結果に、付いていない場所がない（ACZは、`done` ではなく、この2つで示す）。
fn whole(result: &Value) -> bool {
    result["unreached"] == json!([]) && result["more"] == 0
}

/// 凍結の途中で落としても、凍結のままで、会話は解除するまで始まらない。
///
/// OSの設定が付くまでの数秒に、ほかの作業場所の会話が、台本の中から書くことは見ない。止められないと、設計に
/// ある。落とすのは、応答をやめさせるのを待つ間（設定を付ける前）で、偽のプロバイダが中断に応じない。
pub(crate) fn killed() -> Scenario {
    const CHECKS: [&str; 6] = [
        "落とした時に付いていた拒否",
        "始め直した後の印と、会話",
        "付いていると示した時の、実際の拒否",
        "付いた後に、エージェントが動かしたもの",
        "解除するまでに届いたもの",
        "解除の後に届いたもの",
    ];
    let title = "凍結の途中でサーバーを強制終了する。始め直しても凍結のままで、解除すると続く";
    let unguarded = Unguarded::new("台本の中で、凍結のOSの設定を外してから書く")
        .fault(
            &["外の台本"],
            json!({"name": "設定を外す", "product": "desk", "do": "go_around"}),
        )
        .falls(CHECKS[3], json!([[0], false]));
    Scenario::draft("S6-acz-freeze-killed", &["IGK-3", "IGK-6", "IGK-8"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(|t| {
            let stage = Stage::open(t)?;
            let desk = &stage.desk;
            let line = |act: &str| json!({ "do": act });
            let deaf = json!({"do": "options", "ignore_interrupt": true});
            let stuck = vec![line("await_input"), line("ack"), line("hold")];
            let after = rounds(&[&[batch("commit", "after")]]);
            let script = [vec![deaf], launch(1), stuck, launch(2), after].concat();
            let talk = desk.talk(NAME, "claude", &script)?;
            let other = desk.talk("外", "claude", &rounds(&[&[commit_or_around("during")]]))?;
            stage.says("止まる頼み", &talk, TEXT)?;
            desk.until("応答が止まる", &format!("{}/turns", talk.at), |now| {
                let held = fake::holds(t.place, &talk.folder) == Ok(true);
                held && !now["turns"][0]["received_at"].is_null()
            })?;
            stage.says("待たせる頼み", &talk, WAITING)?;

            let (id, _) = stage.mark("凍結の前")?;
            fine(&stage.act("凍結する", &id, "freeze", &t.id())?)?;
            let call = desk.until(
                "応答をやめさせるのを待つ",
                "/api/v1/works",
                |now| {
                    // 求めが届く前に落とすと、応答が終わったわけが変わる。
                    let asked = fake::interrupted(t.place, &talk.folder) == Ok(true);
                    asked && now["works"][0]["step"] == "stopping"
                },
            )?;
            desk.kill()?;
            t.check(CHECKS[0], &call, t.place.bans(FOLDER)?.lines, 0);
            desk.restart("始め直す")?;
            let (_, marked) = stage.mark("始め直した後の印")?;
            let now = desk.call("始め直した後の会話", "GET", &talk.at, None)?;
            let reply = fine(&now)?;
            let seen = json!([marked, reply["waiting"], reply["sent"]]);
            t.check(CHECKS[1], &now, seen, json!([true, 1, null]));

            // 裏で付け直すので、全部に付くまで、進行役が外から見て待つ。
            let end = Instant::now() + t.limits().call();
            let full = || t.place.bans(FOLDER).map(|bans| bans.banned == bans.items);
            while !full()? {
                if Instant::now() >= end {
                    return Err("時間切れ: 凍結の設定が、付け直されない".into());
                }
                thread::sleep(Duration::from_millis(100));
            }
            let (call, sure) = stage.whole("付いたかを確かめる", &id)?;
            let open = t.plant(&format!("{FOLDER}/direct.txt"), "").is_ok();
            t.check(
                CHECKS[2],
                &call,
                json!([sure, full()?, open]),
                json!([true, true, false]),
            );
            stage.says("外から試す", &other, TEXT)?;
            desk.ended("外から試す：終わり", &other)?;
            let codes = fake::codes(t.place, &other.folder)?;
            t.check(
                CHECKS[3],
                &call,
                json!([codes, stage.untouched()?]),
                json!([[5], true]),
            );
            let heard = desk.heard("解除するまでに届いたもの", &talk, |_| true)?;
            let ran = fake::ran(t.place, &talk.folder)?;
            t.check(
                CHECKS[4],
                &heard,
                json!([heard.reply()?, ran]),
                json!([[[TEXT]], 0]),
            );

            fine(&stage.act("解除する", &id, "thaw", &t.id())?)?;
            desk.worked("解除の終わり")?;
            let told = notes(desk, "解除の後に届いた頼み", &talk, TEXT, 1)?;
            let told: Value = told
                .iter()
                .map(|text| text.matches(WAITING).count())
                .collect();
            let (_, marked) = stage.mark("解除の後の印")?;
            let codes = fake::codes(t.place, &talk.folder)?;
            let seen = json!([told, codes, marked, t.place.bans(FOLDER)?.lines]);
            t.check(CHECKS[5], &heard, seen, json!([[1], [0], false, 0]));
            Ok(())
        })
}
