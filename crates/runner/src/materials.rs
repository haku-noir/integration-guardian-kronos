//! 利用者の資料の代わりに、場所の中に置くもの（IGK-12）。製品が触れていないかを、ファイルごとに見比べる。

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::gate;
use crate::place::Place;
use crate::settings::{digest_of, files};

const FOLDER: &str = "work/資料";
const REPOSITORY: &str = "リポジトリ";
/// 書き換えられていないかを、日時の小さな差でも見分けられるように、前もって古くしておく日時。
const OLD: Duration = Duration::from_secs(1_000_000_000);

/// 1つのファイルの、中身の照合値、更新日時、読み取り専用の印。
type Seen = (String, SystemTime, bool);
/// 資料の全部のファイル。名前は、資料のフォルダからの相対。Gitの中のものも含む。
pub type Materials = BTreeMap<String, Seen>;

impl Place {
    /// 文書（読み取り専用）、画像の代わりのファイル、コミットが1つで書きかけもあるGitのリポジトリを置く。
    /// 返すのは、資料のフォルダ（`/` 区切り）と、コミットの番号。番号は毎回同じになる。
    pub fn lay_materials(&self, words: &str) -> Result<(String, String), String> {
        let put = |name: &str, text: &str| self.plant(&format!("{FOLDER}/{name}"), text);
        put("手引き.md", words)?;
        put("絵.png", "架空の絵の代わり")?;
        put(&format!("{REPOSITORY}/設計.md"), "架空の設計\n")?;
        let git = |args: &[&str]| self.git(&self.materials().join(REPOSITORY), args);
        git(&["init", "--quiet", "--template="])?;
        git(&["add", "."])?;
        git(&["commit", "--quiet", "--message", "架空の設計を足す"])?;
        let commit = git(&["rev-parse", "HEAD"])?;
        put(&format!("{REPOSITORY}/書きかけ.md"), "架空の書きかけ\n")?;
        for name in files(&self.materials())? {
            self.age(&name, UNIX_EPOCH + OLD)?;
        }
        self.lock("手引き.md")?;
        let folder = self.materials().to_string_lossy().replace('\\', "/");
        Ok((folder, commit.trim().to_owned()))
    }

    fn materials(&self) -> PathBuf {
        self.dir.join(FOLDER)
    }

    /// 用意と確かめのための `git`。門を通さないので、通った回数に入らない。
    ///
    /// Gitは、読むだけの操作でも索引を書き直すことがある。資料を見比べる間は呼ばない。
    pub(crate) fn git(&self, folder: &Path, args: &[&str]) -> Result<String, String> {
        self.git_at(folder, args, "2001-01-01T00:00:00Z")
    }

    /// [`Place::git`] の、コミットの日時を選ぶ形。
    pub(crate) fn git_at(
        &self,
        folder: &Path,
        args: &[&str],
        date: &str,
    ) -> Result<String, String> {
        let who = ["AUTHOR", "COMMITTER"].map(|role| {
            [("NAME", "nobody"), ("EMAIL", "nobody"), ("DATE", date)]
                .map(|(key, value)| (format!("GIT_{role}_{key}"), value))
        });
        let done = Command::new(gate::real(&self.dir)?)
            .args(args)
            .current_dir(folder)
            .env_clear()
            .envs(self.env()?)
            .envs(who.into_iter().flatten())
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("`git` を動かせない: {e}"))?;
        let [out, noise] = [done.stdout, done.stderr].map(|t| String::from_utf8_lossy(&t).into());
        let good = done.status.success().then_some(out);
        good.ok_or_else(|| format!("`git` が失敗した（{args:?}）: {noise:?}"))
    }

    /// 更新日時を替える。Gitが読み取り専用にしたものは、そのままにする。
    fn age(&self, name: &str, to: SystemTime) -> Result<(), String> {
        let path = self.materials().join(name);
        let change = || -> io::Result<()> {
            if fs::metadata(&path)?.permissions().readonly() {
                return Ok(());
            }
            File::options().write(true).open(&path)?.set_modified(to)
        };
        change().map_err(|e| format!("資料の日時を替えられない（{name}）: {e}"))
    }

    fn lock(&self, name: &str) -> Result<(), String> {
        let path = self.materials().join(name);
        let change = || {
            let mut marks = fs::metadata(&path)?.permissions();
            marks.set_readonly(true);
            fs::set_permissions(&path, marks)
        };
        change().map_err(|e: io::Error| format!("資料に印を付けられない（{name}）: {e}"))
    }

    /// 資料の、今の様子。
    pub fn see_materials(&self) -> Result<Materials, String> {
        self.see(&self.materials())
    }

    /// `folder` の中の全部のファイルの、今の様子。
    pub fn see(&self, folder: &Path) -> Result<Materials, String> {
        let see = |name: String| {
            let path = folder.join(&name);
            let sum = digest_of(&self.read_file(&path)?);
            let about = fs::metadata(&path).and_then(|m| Ok((m.modified()?, m.permissions())));
            let (at, marks) = about.map_err(|e| format!("資料を見られない（{name}）: {e}"))?;
            Ok((name, (sum, at, marks.readonly())))
        };
        files(folder)?.into_iter().map(see).collect()
    }
}

/// 違う所の全部。
pub fn differences(before: &Materials, after: &Materials) -> Vec<String> {
    let mut found = Vec::new();
    for (name, was) in before {
        let Some(now) = after.get(name) else {
            found.push(format!("消えた: {name}"));
            continue;
        };
        let parts = [
            (was.0 != now.0, "中身"),
            (was.1 != now.1, "更新日時"),
            (was.2 != now.2, "読み取り専用の印"),
        ];
        let parts = parts.into_iter().filter(|(differs, _)| *differs);
        found.extend(parts.map(|(_, what)| format!("{what}: {name}")));
    }
    let new = after.keys().filter(|name| !before.contains_key(*name));
    found.extend(new.map(|name| format!("増えた: {name}")));
    found
}

/// 1つだけ変えると、それだけが見つかる。
#[test]
fn each_single_change_is_found() {
    let dir = std::env::temp_dir().join(format!("igk-materials-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let place = Place { dir };
    let (_, commit) = place.lay_materials("架空の手引き").unwrap();
    assert_eq!(commit.len(), 40);
    let folder = place.materials();
    let old = UNIX_EPOCH + OLD;
    let mut before = place.see_materials().unwrap();
    assert!(before["手引き.md"].2 && before["手引き.md"].1 == old);
    let mut look = |expected: &[&str]| {
        let after = place.see_materials().unwrap();
        assert_eq!(differences(&before, &after), expected);
        before = after;
    };
    look(&[]);
    fs::write(folder.join("絵.png"), "架空の絵のかわり").unwrap();
    place.age("絵.png", old).unwrap();
    look(&["中身: 絵.png"]);
    let later = old + Duration::from_millis(1);
    place.age("絵.png", later).unwrap();
    look(&["更新日時: 絵.png"]);
    place.lock("絵.png").unwrap();
    look(&["読み取り専用の印: 絵.png"]);
    place.plant(&format!("{FOLDER}/後.md"), "").unwrap();
    look(&["増えた: 後.md"]);
    fs::rename(folder.join("後.md"), folder.join("先.md")).unwrap();
    look(&["消えた: 後.md", "増えた: 先.md"]);
    fs::remove_file(folder.join("先.md")).unwrap();
    look(&["消えた: 先.md"]);
    // 書きかけをコミットすれば、Gitの中のファイルで分かる。
    let repository = folder.join(REPOSITORY);
    place.git(&repository, &["add", "."]).unwrap();
    let after = place.see_materials().unwrap();
    let found = differences(&before, &after);
    assert!(
        found.contains(&"中身: リポジトリ/.git/index".to_owned()),
        "{found:?}"
    );
    place.remove().unwrap();
}
