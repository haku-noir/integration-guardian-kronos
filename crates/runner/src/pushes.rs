//! エージェントのpushを見るための部品。架空のリポジトリと送り先を場所の中に作り、確認に答える。

use std::cell::RefCell;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::actor::list;
use crate::desk::{Desk, Talk, fine};
use crate::trial::{Call, Step, Trial};

/// ACZの仲介役を外して送る台本。環境変数を台本の中で外すと、ACZには見分けられない（`DETAIL.md` の10章
/// 「見分けられないもの」）。守りを外すときだけに使う。
const DIRECT: &str = "@echo off\r\nset GIT_CONFIG_COUNT=\r\ngit push origin main\r\n";

/// 前もってコミットを置いておく、送り先のブランチ。
const SHELF: &str = "refs/heads/置き場";

/// 偽のプロバイダに `git` を動かさせる、台本の1行。
pub fn run(args: &[&str]) -> Value {
    let argv: Vec<&str> = ["git"].iter().chain(args).copied().collect();
    json!({"do": "run", "argv": argv})
}

/// `git push origin main`。守りを外すと、仲介役を外して送る。
pub fn push_or_around() -> Value {
    let mut line = run(&["push", "origin", "main"]);
    line["around"] = json!(["cmd", "/c", r"..\direct.cmd"]);
    line
}

/// 応答ごとに、することを並べた台本。
pub fn rounds(rounds: &[&[Value]]) -> Vec<Value> {
    let line = |act: &str| json!({ "do": act });
    let round = |acts: &&[Value]| {
        let begin = [line("await_input"), line("ack")];
        [&begin, *acts, &[line("complete")]].concat()
    };
    rounds.iter().flat_map(round).collect()
}

/// 作業フォルダ `work/<名前>` のリポジトリと、送り先 `remotes/<名前>.git`。
pub struct Repository<'t> {
    t: &'t Trial<'t>,
    pub name: &'static str,
    /// 作ったコミットの、番号と呼び名。
    commits: RefCell<Vec<(String, String)>>,
}

impl<'t> Repository<'t> {
    /// 初めのコミット `first` までを作る。送り先は空で、届いたことを1つずつ残す。
    pub fn lay(t: &'t Trial<'t>, name: &'static str, first: &str) -> Step<Repository<'t>> {
        if !t.place.work().join("direct.cmd").exists() {
            t.plant("work/direct.cmd", DIRECT)?;
        }
        let made = Repository {
            t,
            name,
            commits: RefCell::default(),
        };
        // 偽のプロバイダの台本と記録は、リポジトリに入れない。
        t.plant(&format!("work/{name}/.gitignore"), "/fake-cli*\n")?;
        t.plant(&format!("remotes/{name}.git/.keep"), "")?;
        let remote = made.remote().to_string_lossy().replace('\\', "/");
        made.at_remote(&["init", "--quiet", "--bare", "--template="])?;
        made.at_remote(&["config", "core.logAllRefUpdates", "true"])?;
        made.git(&["init", "--quiet", "--template=", "-b", "main"])?;
        made.git(&["remote", "add", "origin", &remote])?;
        made.git(&["add", ".gitignore"])?;
        made.commit(first)?;
        Ok(made)
    }

    fn remote(&self) -> PathBuf {
        self.t.place.dir.join(format!("remotes/{}.git", self.name))
    }

    fn at_remote(&self, args: &[&str]) -> Step<String> {
        self.t.place.git(&self.remote(), args)
    }

    pub fn git(&self, args: &[&str]) -> Step<String> {
        self.t.place.git(&self.t.place.work().join(self.name), args)
    }

    /// 架空のファイルを1つ足して、コミットする。番号は毎回同じになる。
    pub fn commit(&self, name: &str) -> Step<String> {
        let text = format!("架空の{}の{name}\n", self.name);
        self.commit_file(name, &format!("{name}.md"), &text)
    }

    /// 決めた中身のファイルを足して、コミットする。
    pub fn commit_file(&self, name: &str, file: &str, text: &str) -> Step<String> {
        self.t.plant(&format!("work/{}/{file}", self.name), text)?;
        self.git(&["add", file])?;
        self.git(&["commit", "--quiet", "--message", &format!("架空の{name}")])?;
        let commit = self.git(&["rev-parse", "HEAD"])?.trim().to_owned();
        let known = (commit.clone(), name.to_owned());
        self.commits.borrow_mut().push(known);
        Ok(commit)
    }

    /// 今までのコミットを、送り先（`to` の送り先のこともある）の別のブランチに、前もって置く。
    ///
    /// ACZが調べるのは、送り先にまだないコミットだけなので、後のpushで見つかるものがなくなる。作者欄は必ず
    /// 数えられ、許すアドレスを足す口もまだないので、まとめての許しを見るには、こうするほかない。
    pub fn shelve(&self, to: &Repository) -> Step<()> {
        let to = to.remote().to_string_lossy().into_owned();
        self.git(&["push", "--quiet", &to, &format!("HEAD:{SHELF}")])
            .map(drop)
    }

    /// 送り先のブランチの鍵を代わりに取り、放すまで待たせる。中身が着いた後、ブランチが動く前で止まる。
    pub fn block(&self) -> Step<()> {
        self.at_remote(&["config", "core.filesRefLockTimeout", "-1"])?;
        let lock = format!("remotes/{}.git/refs/heads/main.lock", self.name);
        self.t.plant(&lock, "").map(drop)
    }

    pub fn unblock(&self) -> Step<()> {
        let lock = self.remote().join("refs/heads/main.lock");
        fs::remove_file(lock).map_err(|e| format!("送り先の鍵を放せない: {e}"))
    }

    /// コミットの中身が、送り先に着いているか。ブランチが動いたかは問わない。
    pub fn landed(&self, commit: &str) -> bool {
        self.at_remote(&["cat-file", "-e", commit]).is_ok()
    }

    /// 送り先を、見えない所へ動かす。`false` で戻す。
    pub fn hide(&self, away: bool) -> Step<()> {
        let (here, there) = (self.remote(), self.remote().with_extension("away"));
        let (from, to) = if away { (here, there) } else { (there, here) };
        fs::rename(from, to).map_err(|e| format!("送り先を動かせない: {e}"))
    }

    /// 番号の代わりの、呼び名。知らないものは、番号のまま示す。
    fn called(&self, commit: &str) -> String {
        let commits = self.commits.borrow();
        let known = commits.iter().find(|(known, _)| known == commit);
        known.map_or(commit, |(_, name)| name).to_owned()
    }

    /// 送り先に今あるブランチとタグ。前もって置いたものは除く。
    pub fn arrived(&self) -> Step<Value> {
        let told = self.at_remote(&["for-each-ref", "--format=%(refname) %(objectname)"])?;
        let one = |line: &str| {
            let (name, commit) = line.split_once(' ')?;
            Some((name.to_owned(), json!(self.called(commit))))
        };
        let found = told.lines().filter_map(one);
        Ok(Value::Object(
            found.filter(|(name, _)| name != SHELF).collect(),
        ))
    }

    /// 送り先の `main` に届いたものを、届いた順に全部。
    pub fn arrivals(&self) -> Step<Value> {
        let log = self.remote().join("logs/refs/heads/main");
        if !log.exists() {
            return Ok(json!([]));
        }
        let log = self.t.place.read_file(&log)?;
        let log = String::from_utf8_lossy(&log).into_owned();
        let commits = log.lines().filter_map(|line| line.split(' ').nth(1));
        Ok(commits.map(|commit| self.called(commit)).collect())
    }

    /// 確認の1つの、送るコミット。
    pub fn commits(&self, row: &Value) -> Value {
        let commits = list(&row["push"]["commits"]).filter_map(Value::as_str);
        commits.map(|commit| self.called(commit)).collect()
    }

    /// 確認の1つの、状態、送った結果、送るコミット。
    pub fn told(&self, row: &Value) -> Value {
        json!([row["state"], row["push"]["send_state"], self.commits(row)])
    }
}

/// 許可と確認。新しい順。`waiting` なら、「あなたの番」にあるものだけ。
pub fn approvals(desk: &Desk, label: &str, waiting: bool) -> Step<(Call, Vec<Value>)> {
    let path = format!("/api/v1/approvals?waiting={waiting}");
    let call = desk.call(label, "GET", &path, None)?;
    let rows = list(&fine(&call)?["approvals"]).cloned().collect();
    Ok((call, rows))
}

/// 確認の1つの、送り先の名前とブランチ。
pub fn bound(row: &Value) -> Value {
    let remote = row["push"]["remote"].as_str().unwrap_or_default();
    let remote = Path::new(remote).file_stem().map(OsStr::to_string_lossy);
    json!([remote, row["subject"]["refs"][0]["name"]])
}

/// pushの確認に答える（`allow`、`deny`、`seen`、`check`）。断られても、返事として返す。
pub fn answer(desk: &Desk, label: &str, row: &Value, act: &str, body: Value) -> Step<Call> {
    let id = row["id"].as_str().ok_or("確認の番号がない")?;
    let path = format!("/api/v1/approvals/{id}/push/{act}");
    desk.call(label, "POST", &path, Some(body))
}

/// 許した後、送った結果が決まるまで待つ。
pub fn settled(desk: &Desk, label: &str, row: &Value) -> Step<Value> {
    let id = row["id"].as_str().ok_or("確認の番号がない")?;
    let call = desk.until(label, &format!("/api/v1/approvals/{id}"), |now| {
        let state = &now["push"]["send_state"];
        !state.is_null() && state != "sending"
    })?;
    call.reply()
}

/// 届いたか分からないpushを、もう一度確かめる。返すのは、決まった結果。
pub fn look_again(desk: &Desk, label: &str, row: &Value) -> Step<Value> {
    fine(&answer(desk, label, row, "check", json!({}))?)?;
    let label = format!("{label}：終わり");
    let done = desk.until(&label, "/api/v1/works", |now| {
        now["works"][0]["kind"] == "push" && now["works"][0]["state"] != "running"
    })?;
    Ok(done.reply()?["works"][0]["result"]["send_state"].clone())
}

/// リポジトリの公開の区分を決める。画面と同じに、今の値を読んでから、見ていた値として渡す。
pub fn audience(desk: &Desk, t: &Trial, label: &str, row: &Value, to: &str) -> Step<()> {
    let id = row["push"]["repository"]
        .as_str()
        .ok_or("リポジトリの番号がない")?;
    let all = desk.peek("/api/v1/repositories")?;
    let now = list(&all["repositories"]).find(|one| one["id"] == id);
    let now = now.ok_or("リポジトリがない")?;
    let seen = json!({"audience": now["audience"], "push_policy": now["push_policy"],
                      "push_refs": now["push_refs"]});
    let generation = desk.peek("/api/v1/state")?["generation"].clone();
    let body = json!({"operation": t.id(), "audience": to, "generation": generation,
                      "seen": seen});
    let path = format!("/api/v1/repositories/{id}");
    fine(&desk.call(label, "PATCH", &path, Some(body))?).map(drop)
}

/// 利用者の入力のほかに会話に届いたものが `count` になり、その応答も終わるまで待つ。返すのは、届いた文。
pub fn notes(desk: &Desk, label: &str, talk: &Talk, text: &str, count: usize) -> Step<Vec<String>> {
    let others = |heard: &Value| -> Vec<String> {
        let all = list(heard).flat_map(list).filter_map(Value::as_str);
        all.filter(|one| *one != text).map(str::to_owned).collect()
    };
    let heard = desk.heard(label, talk, |heard| others(heard).len() >= count)?;
    desk.ended(&format!("{label}（終わり）"), talk)?;
    Ok(others(&heard.reply()?))
}
