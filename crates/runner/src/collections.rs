//! KBPの取り込み元にする、架空のGitのリポジトリと、検索の返事の読み方。
//!
//! 取り込み元の登録と `sync` は、約束の一覧にない。渡す項目は、KBPの使い方の表示から読んだ。

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::actor::list;
use crate::place::Place;
use crate::plan::Allowed;
use crate::scenario::Draft;
use crate::scenarios::Stage;
use crate::sends::{first, proposing};
use crate::trial::{Call, Step};

/// 作業フォルダ `work/<名前>` のリポジトリ。取り込み元の名前も、同じにする。
pub(crate) struct Shelf<'t> {
    place: &'t Place,
    pub name: &'static str,
}

impl<'t> Shelf<'t> {
    /// `files`（名前と中身）を、初めのコミットにする。コミットの番号は、毎回同じになる。
    pub fn lay(place: &'t Place, name: &'static str, files: &[(&str, &str)]) -> Step<Shelf<'t>> {
        let shelf = Shelf { place, name };
        let folder = place.work().join(name);
        fs::create_dir(folder).map_err(|e| format!("リポジトリを作れない: {e}"))?;
        shelf.git(&["init", "--quiet", "--template=", "-b", "main"])?;
        let files: Vec<_> = (files.iter().map(|(name, text)| (*name, Some(*text)))).collect();
        shelf.change(&files)?;
        Ok(shelf)
    }

    pub fn git(&self, args: &[&str]) -> Step<String> {
        self.place.git(&self.place.work().join(self.name), args)
    }

    /// ファイルを足すか、替えるか、消す（中身が `None`）。コミットはしない。
    pub fn write(&self, files: &[(&str, Option<&str>)]) -> Step<()> {
        for (name, text) in files {
            let path = self.place.work().join(self.name).join(name);
            if path.exists() {
                // 場所の外のものと、リンクは、ここで断る。
                self.place.read_file(&path)?;
                fs::remove_file(&path).map_err(|e| format!("消せない（{name}）: {e}"))?;
            }
            if let Some(text) = text {
                let name = format!("work/{}/{name}", self.name);
                self.place.plant(&name, text)?;
            }
        }
        Ok(())
    }

    /// リポジトリを、見えない所へ動かす。`false` で戻す。
    pub fn hide(&self, away: bool) -> Step<()> {
        let [here, there] = ["", "（見えない所）"]
            .map(|more| self.place.work().join(format!("{}{more}", self.name)));
        let (from, to) = if away { (here, there) } else { (there, here) };
        fs::rename(from, to).map_err(|e| format!("リポジトリを動かせない: {e}"))
    }

    /// 替えて、コミットする。返すのは、コミットの番号。
    pub fn change(&self, files: &[(&str, Option<&str>)]) -> Step<String> {
        self.write(files)?;
        self.git(&["add", "--all"])?;
        self.git(&["commit", "--quiet", "--message", "架空の変更"])?;
        self.head()
    }

    pub fn head(&self) -> Step<String> {
        Ok(self.git(&["rev-parse", "HEAD"])?.trim().to_owned())
    }

    /// 最新のコミットの日時を、`date` にする。コミットの番号は変わる。
    pub fn redate(&self, date: &str) -> Step<()> {
        let folder = self.place.work().join(self.name);
        let words = [
            "commit",
            "--quiet",
            "--amend",
            "--no-edit",
            "--reset-author",
        ];
        self.place.git_at(&folder, &words, date).map(drop)
    }

    /// リポジトリID。初めのコミットの番号（約束の2章）。
    pub fn id(&self) -> Step<String> {
        let first = self.git(&["rev-list", "--max-parents=0", "HEAD"])?;
        Ok(first.trim().to_owned())
    }
}

/// `who` に送れない値。
pub(crate) fn deny(who: &[&str]) -> Value {
    let except: Value = who.iter().map(|one| (*one, json!("deny"))).collect();
    json!({"all": "allow", "except": except})
}

/// パスの型と、その型だけの送れない相手。いなければ、取り込み元の全体の値になる。
pub(crate) fn rules(rows: &[(&str, &[&str])]) -> Value {
    let rule = |(pattern, who): &(&str, &[&str])| match who {
        [] => json!({"pattern": pattern, "class": "document"}),
        _ => json!({"pattern": pattern, "class": "document", "ai": deny(who)}),
    };
    rows.iter().map(rule).collect()
}

impl Stage<'_> {
    /// 利用者が、`who` に送れない資料を台帳に載せる。
    pub(crate) fn paper(&self, label: &str, title: &str, text: &str, who: &[&str]) -> Step<String> {
        let input = json!({"class": "paper", "title": title, "summary": text, "place": "架空の棚",
                           "ai": deny(who)});
        let ask = self.person.ask("kbp", label, &["source", "add"]);
        first(&self.change(ask.input(input))?, "source")
    }

    /// 利用者が、取り込み元を登録する。`who` は、全体の値で送れない相手。
    pub(crate) fn collect(
        &self,
        label: &str,
        shelf: &Shelf,
        who: &[&str],
        rules: Value,
    ) -> Step<()> {
        let place = self.t.place.work().join(shelf.name);
        let input = json!({"name": shelf.name, "place": place, "ai": deny(who), "rules": rules});
        let ask = self.person.ask("kbp", label, &["collection", "add"]);
        self.change(ask.input(input)).map(drop)
    }

    /// `kbp.toml` に `lines` を足した、別の設定のフォルダ。同じ項目があれば、`lines` の方にする。呼び出しの `KBP_CONFIG` に渡す。
    pub(crate) fn configured(&self, name: &str, lines: &str) -> Step<PathBuf> {
        let place = self.t.place;
        let text = place.read_file(&place.dir.join("config/kbp.toml"))?;
        let text = String::from_utf8_lossy(&text).into_owned();
        let key = |line: &str| line.split_once(" = ").map(|(key, _)| key.to_owned());
        let given: Vec<_> = lines.lines().map(key).collect();
        let kept = text.lines().filter(|line| !given.contains(&key(line)));
        let text = kept.collect::<Vec<_>>().join("\n") + "\n" + lines;
        place.plant(&format!("turn/{name}/kbp.toml"), &text)?;
        Ok(place.dir.join("turn").join(name))
    }

    /// 利用者が、全部の取り込み元を読み直させる。検索が先に読み直す時間に、頼らないため。
    pub(crate) fn sync(&self, label: &str) -> Step<Call> {
        self.person.ask("kbp", label, &["sync"]).run()
    }
}

/// 登録と読み直しの呼び出しで、出ると分かっている違反。
pub(crate) fn collecting(draft: Draft, at: &[&'static str]) -> Draft {
    let reason = "KBPだけが持つ操作（collection・sync）で、約束の一覧にない";
    at.iter().fold(draft, |draft, at| {
        draft.allow(Allowed {
            reason,
            ..proposing(at)
        })
    })
}

/// 検索の返事の、欄の名前。
pub(crate) const PARTS: [&str; 3] = ["knowledge", "documents", "past"];

/// 検索の返事の、全部の欄の項目。断りなら、空。
pub(crate) fn found(reply: &Value) -> impl Iterator<Item = &Value> {
    PARTS
        .iter()
        .flat_map(|part| list(&reply["data"][part]["items"]))
}

/// 返事にある知らせの記号。同じものは、1つにする。
pub(crate) fn codes(reply: &Value) -> String {
    let codes = list(&reply["warnings"]).filter_map(|one| one["code"].as_str());
    let codes: BTreeSet<&str> = codes.collect();
    codes.into_iter().collect::<Vec<_>>().join(" ")
}

/// 替えて、消して、戻しても、コミットの番号は毎回同じ。
#[test]
fn the_same_changes_make_the_same_commits() {
    let make = |at: &str| {
        let dir = std::env::temp_dir().join(format!("igk-shelf-{at}-{}", std::process::id()));
        fs::create_dir_all(dir.join("work")).unwrap();
        let place = Place { dir };
        let shelf = Shelf::lay(&place, "棚", &[("a.md", "一"), ("b/c.md", "二")]).unwrap();
        let first = shelf.head().unwrap();
        let second = shelf
            .change(&[("a.md", Some("三")), ("b/c.md", None)])
            .unwrap();
        let files = shelf
            .git(&["ls-tree", "-r", "--name-only", "HEAD"])
            .unwrap();
        assert_eq!((files.trim(), shelf.id()), ("a.md", Ok(first.clone())));
        assert_eq!(shelf.git(&["show", "HEAD:a.md"]).unwrap(), "三");
        place.remove().unwrap();
        (first, second)
    };
    let (one, two) = (make("one"), make("two"));
    assert!(one == two && one.0 != one.1);
}
