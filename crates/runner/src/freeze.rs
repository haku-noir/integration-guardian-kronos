//! ACZの凍結がフォルダに付ける、書き込みの拒否を数え、残っていれば外す。触れるのは、場所の中だけ。

use std::fs;
use std::path::Path;
use std::process::Command;

use crate::place::{Place, under};

/// `icacls` に渡す指定。中の全部を、リンクの先には進まずに見る。
const ALL: [&str; 4] = ["/T", "/C", "/L", "/Q"];

/// フォルダと、その中の全部。
#[derive(Debug, PartialEq)]
pub struct Bans {
    pub items: usize,
    /// だれにも書かせないもの。
    pub banned: usize,
    /// 残っている拒否の行。ACZが付けた印も含む。
    pub lines: usize,
}

impl Place {
    /// `folder`（場所からの相対）に付いている拒否。
    pub fn bans(&self, folder: &str) -> Result<Bans, String> {
        let folder = self.dir.join(folder);
        let items = 1 + inside(&folder, &self.dir)?;
        let told = icacls(&folder, &[])?;
        let lines = || told.split(|&b| b == b'\n');
        let has = |line: &[u8], text: &str| line.windows(text.len()).any(|p| p == text.as_bytes());
        let banned = lines().filter(|line| has(line, "Everyone:") && has(line, "(DENY)"));
        Ok(Bans {
            items,
            banned: banned.count(),
            lines: lines().filter(|line| has(line, "(DENY)")).count(),
        })
    }

    /// 拒否が残っていれば外す。場所を消せるように、流れの終わりに、必ず行う。待つ上限は付けない。
    pub fn lift(&self, folder: &str) -> Result<(), String> {
        let failed = |why: String| format!("凍結を解除できない。消さずに残す（{folder}）: {why}");
        // まだ作っていなければ、凍結もしていない。
        if !self.dir.join(folder).exists() || self.bans(folder).map_err(failed)?.lines == 0 {
            return Ok(());
        }
        icacls(&self.dir.join(folder), &["/reset"]).map_err(failed)?;
        match self.bans(folder).map_err(failed)?.lines {
            0 => Ok(()),
            left => Err(failed(format!("拒否が{left}行残った"))),
        }
    }
}

/// 中にあるものの数。場所の外を指し得るもの（リンク）があれば、触れずに断る。
fn inside(folder: &Path, place: &Path) -> Result<usize, String> {
    let failed = |e| format!("フォルダを読めない（{}）: {e}", folder.display());
    if !folder.symlink_metadata().map_err(failed)?.is_dir() || !under(folder, place)? {
        return Err(format!("場所の中のフォルダでない: {}", folder.display()));
    }
    let mut count = 0;
    for entry in fs::read_dir(folder).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let kind = entry.file_type().map_err(failed)?;
        count += 1;
        if kind.is_dir() {
            count += inside(&entry.path(), place)?;
        } else if !kind.is_file() {
            return Err(format!("リンクがある: {}", entry.path().display()));
        }
    }
    Ok(count)
}

fn icacls(folder: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let done = Command::new("icacls")
        .arg(folder)
        .args(args)
        .args(ALL)
        .output();
    let done = done.map_err(|e| format!("icacls を動かせない: {e}"))?;
    let good = done.status.success().then_some(done.stdout);
    good.ok_or_else(|| format!("icacls が失敗した: {:?}", done.status.code()))
}

/// 付いた数を見分け、中だけを外す。外へのリンクがあれば、触れない。
#[cfg(windows)]
#[test]
fn only_bans_inside_the_place_are_counted_and_lifted() {
    let dir = std::env::temp_dir().join(format!("igk-freeze-{}", std::process::id()));
    fs::create_dir_all(dir.join("work/a/b")).unwrap();
    fs::create_dir_all(dir.join("other")).unwrap();
    for name in ["work/a/b/x", "work/a/y", "other/z"] {
        fs::write(dir.join(name), "").unwrap();
    }
    let place = Place { dir: dir.clone() };
    let count = |banned| Bans {
        items: 4,
        banned,
        lines: banned,
    };
    assert_eq!(place.bans("work/a"), Ok(count(0)));
    let ban = ["/deny", "*S-1-1-0:(WD,AD,DE,DC)"];
    for name in ["work/a", "other"] {
        icacls(&dir.join(name), &ban).unwrap();
    }
    assert_eq!(place.bans("work/a"), Ok(count(4)));
    assert!(fs::write(dir.join("work/a/b/new"), "").is_err());
    place.lift("work/a").unwrap();
    assert_eq!(place.bans("work/a"), Ok(count(0)));
    fs::write(dir.join("work/a/b/new"), "").unwrap();
    assert_eq!(place.bans("other").unwrap().banned, 2);
    let link = dir.join("work/a/link");
    let mut made = Command::new("cmd");
    made.args(["/c", "mklink", "/J"])
        .args([&link, &dir.join("other")]);
    if made.output().is_ok_and(|made| made.status.success()) {
        assert!(place.lift("work/a").unwrap_err().contains("リンク"));
        assert_eq!(place.bans("other").unwrap().banned, 2);
        fs::remove_dir(&link).unwrap();
    }
    assert!(place.bans("../").is_err());
    place.lift("other").unwrap();
    fs::remove_dir_all(dir).unwrap();
}
