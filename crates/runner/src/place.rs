//! 1回の流れに1つ使う、別のフォルダ。製品には、この中だけが見えるようにする。

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf, absolute};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::thread;
use std::time::Duration;

use flate2::read::MultiGzDecoder;
use regex::{Regex, bytes};
use serde_json::{Value, json};

use crate::PRODUCTS;
use crate::gate;
use crate::marks::{Marked, fill};
use crate::settings::{Settings, files, line};

/// 受け継いでよい環境変数。外す名前を並べると漏れるので、要るものだけを渡す。
const KEPT: [&str; 11] = [
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
    "PATHEXT",
    "OS",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "LANG",
    "LC_ALL",
    "TZ",
];

/// 環境変数と、それが指す、場所の中のフォルダ。
const FOLDERS: [(&str, &str); 14] = [
    ("WMH_DATA", "data/cosmos"),
    ("KBP_DATA", "data/cosmos"),
    ("ACZ_DATA", "data/cosmos"),
    ("WMH_CONFIG", "config"),
    ("KBP_CONFIG", "config"),
    ("ACZ_CONFIG", "config"),
    // `*_DATA` と `*_CONFIG` を見落とす製品があっても、本物に届かないようにする。
    ("LOCALAPPDATA", "home/local"),
    ("APPDATA", "home/roaming"),
    ("USERPROFILE", "home"),
    ("HOME", "home"),
    ("XDG_DATA_HOME", "home/share"),
    ("XDG_CONFIG_HOME", "home/config"),
    ("TEMP", "temp"),
    ("TMP", "temp"),
];

/// 場所が決める環境変数。シナリオからは替えられない。
pub fn is_fixed(name: &str) -> bool {
    let mut names = FOLDERS.iter().map(|(name, _)| *name).chain(["PATH"]);
    names.any(|fixed| fixed.eq_ignore_ascii_case(name))
}

/// 製品が書くフォルダ。進行役と中継役が書く所（`turn`、`records`）には、渡した文が残るので、入れない。
const WRITTEN: [&str; 6] = ["data", "config", "home", "temp", "work", "copies"];

/// 印を替える前の台本。
const SCRIPT: &str = "faults-marked.json";

pub struct Place {
    pub dir: PathBuf,
}

impl Place {
    /// `uses` は、動かす製品。中継役は、使わない製品の分も置く。置かないと、利用者が入れた本物が
    /// `PATH` から見つかってしまう。ACZだけは、使わなければ置かず、`PATH` からも外す。KBPは、`acz` が
    /// 見つかれば呼び、見つからなければ、ACZを入れていないPCとして動くため。
    pub fn create(
        settings: &Settings,
        name: &str,
        uses: &[&str],
        faults: &[&Value],
    ) -> Result<Place, String> {
        let failed = |e: io::Error| format!("場所を作れない: {e}");
        not_real_data(&settings.places, |name| env::var_os(name))?;
        let place = Place {
            dir: settings.places.join(name),
        };
        fs::create_dir_all(place.dir.parent().unwrap_or(&settings.places)).map_err(failed)?;
        // 前の試験の残りを使わないように、もうあれば止める。
        fs::create_dir(&place.dir).map_err(failed)?;
        let folders = FOLDERS.iter().map(|(_, folder)| *folder);
        for folder in folders.chain(["relay", "records", "work", "turn"]) {
            fs::create_dir_all(place.dir.join(folder)).map_err(failed)?;
        }

        let mut real = BTreeMap::new();
        for product in uses {
            let given = settings
                .products
                .get(product)
                .ok_or_else(|| format!("設定に {product} の指定がない"))?;
            // 1つのフォルダにまとめると、Windowsでは、隣にある本物を中継役より先に見つける。
            let folder = place.dir.join("real").join(product);
            let exe = match &given.folder {
                Some(source) => {
                    let of_exe = given.exe.strip_prefix(source);
                    let of_exe = of_exe.map_err(|_| format!("{product} の exe が、folder の外"))?;
                    for name in files(source)?
                        .iter()
                        .filter(|name| Path::new(name) != of_exe)
                    {
                        link(&source.join(name), &folder.join(name)).map_err(failed)?;
                    }
                    folder.join(of_exe)
                }
                None => folder.join(executable(product)),
            };
            link(&given.exe, &exe).map_err(failed)?;
            real.insert(product, exe);
        }
        let placed = |product: &&&str| **product != "acz" || uses.contains(product);
        for product in PRODUCTS.iter().filter(placed) {
            link(&settings.relay, &place.relay(product)).map_err(failed)?;
        }
        let relay = json!({
            "real": real,
            "records": "../records",
            "contracts": settings.contracts,
        });
        let write = |name: &str, value: Value| {
            fs::write(place.dir.join("relay").join(name), value.to_string()).map_err(failed)
        };
        write("relay.json", relay)?;
        // 混んだPCで、WMHとGitを待ちきれずに断ることも、検索の前の読み直しが間に合わないこともないように、
        // 待つ上限を長くする。
        place.kbp_config(
            "peer_wait_seconds = 30\nreread_wait_seconds = 30\ngit_wait_seconds = 60\n",
        )?;
        if !faults.is_empty() {
            let script = json!({ "faults": faults });
            write(SCRIPT, script.clone())?;
            write("faults.json", script)?;
        }

        // `PATH` の先頭は中継役のフォルダなので、製品もエージェントも、門を先に見つける。
        let reads = match (uses.contains(&"acz"), uses.contains(&"kbp")) {
            (true, _) => Some(gate::Reads::Inside),
            (false, kbp) => kbp.then_some(gate::Reads::Given),
        };
        if let Some(reads) = reads {
            gate::install(&place.dir, &settings.launcher, &settings.git, reads)?;
        }
        let made = Command::new(&settings.git)
            .args(["init", "--quiet", "--bare", "--template=", "remote.git"])
            .current_dir(&place.dir)
            .env_clear()
            .envs(place.env()?)
            .stdin(Stdio::null())
            .output();
        match made {
            Ok(output) if output.status.success() => Ok(place),
            Ok(output) => Err(format!(
                "偽の送り先を作れない: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )),
            Err(e) => Err(format!("偽の送り先を作れない（git）: {e}")),
        }
    }

    /// KBPは、`PATH` より先に、設定に書いた場所を見るので、中継役を書く。`waits` は、待つ上限の行。
    fn kbp_config(&self, waits: &str) -> Result<(), String> {
        let wmh = json!(self.relay("wmh").to_string_lossy());
        let text = format!("wmh = {wmh}\n{waits}");
        fs::write(self.dir.join("config/kbp.toml"), text)
            .map_err(|e| format!("KBPの設定を書けない: {e}"))
    }

    /// KBPの待ちを、初めの値に戻す。ACZは、KBPを2秒で打ち切るので、長く待たせない。
    pub fn usual_waits(&self) -> Result<(), String> {
        self.kbp_config("")
    }

    pub fn relay(&self, product: &str) -> PathBuf {
        self.dir.join("relay").join(executable(product))
    }

    /// 台本の印を替える。中継役が書きかけを読まないように、別の名前で書いてから置き換える。
    pub fn fill(&self, done: &[Marked]) -> Result<(), String> {
        let folder = self.dir.join("relay");
        if !folder.join(SCRIPT).exists() {
            return Ok(()); // この流れに、台本はない。
        }
        let script: Value = serde_json::from_slice(&self.read_file(&folder.join(SCRIPT))?)
            .map_err(|e| format!("台本を読み解けない: {e}"))?;
        let next = folder.join("faults.tmp");
        fs::write(&next, fill(&script, done).to_string())
            .and_then(|()| fs::rename(&next, folder.join("faults.json")))
            .map_err(|e| format!("台本を置き換えられない: {e}"))
    }

    /// 本物の写しの場所。中継役に渡したものと同じ。
    pub fn real(&self, product: &str) -> Result<PathBuf, String> {
        let text = self.read_file(&self.dir.join("relay/relay.json"))?;
        let given: Value = serde_json::from_slice(&text).unwrap_or_default();
        let real = given["real"][product].as_str().map(PathBuf::from);
        real.ok_or_else(|| format!("{product} の本物の場所が分からない"))
    }

    pub fn records(&self) -> PathBuf {
        self.dir.join("records")
    }

    /// 製品の作業フォルダ。
    pub fn work(&self) -> PathBuf {
        self.dir.join("work")
    }

    /// 製品に渡す環境変数の全部。操作する人などは、呼ぶ側が足す。
    pub fn env(&self) -> Result<BTreeMap<String, OsString>, String> {
        self.env_from(|name| env::var_os(name))
    }

    fn env_from(
        &self,
        parent: impl Fn(&str) -> Option<OsString>,
    ) -> Result<BTreeMap<String, OsString>, String> {
        let kept = KEPT.iter().filter_map(|name| Some((*name, parent(name)?)));
        let folders = FOLDERS
            .iter()
            .map(|(name, folder)| (*name, self.dir.join(folder).into_os_string()));
        let mut env: BTreeMap<String, OsString> = kept
            .chain(folders)
            .map(|(name, value)| (name.to_owned(), value))
            .collect();
        let path = parent("PATH").unwrap_or_default();
        let with_acz = self.relay("acz").exists();
        let acz = format!("acz{}", env::consts::EXE_SUFFIX);
        let kept = env::split_paths(&path).filter(|own| with_acz || !own.join(&acz).exists());
        let path = [self.dir.join("relay")].into_iter().chain(kept);
        let path = env::join_paths(path).map_err(|e| format!("PATH を作れない: {e}"))?;
        env.insert("PATH".into(), path);
        env.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
        Ok(env)
    }

    /// 呼び出しに渡す最後の値で、データの根元と設定が、場所の外を指していないかを見る。
    pub fn check_roots(
        &self,
        env: &BTreeMap<String, OsString>,
        args: &[String],
    ) -> Result<(), String> {
        for (name, folder) in env.iter().filter(|(n, _)| is_fixed(n) && *n != "PATH") {
            self.inside(name, Path::new(folder))?;
            if name.to_ascii_uppercase().ends_with("_CONFIG") {
                self.check_config(Path::new(folder))?;
            }
        }
        for (index, arg) in args.iter().enumerate() {
            let given = match arg.strip_prefix("--data") {
                Some("") => args.get(index + 1).map(String::as_str),
                Some(rest) => rest.strip_prefix('='),
                None => None,
            };
            if let Some(given) = given {
                self.inside("--data", Path::new(given))?;
            }
        }
        Ok(())
    }

    fn check_config(&self, folder: &Path) -> Result<(), String> {
        match fs::read_to_string(self.work().join(folder).join("cosmos.toml")) {
            Ok(text) => {
                let table: toml::Table = toml::from_str(&text).map_err(|e| {
                    format!("cosmos.toml の{}行目: TOMLとして読めない", line(&text, &e))
                })?;
                match table.get("data_root").map(|root| root.as_str()) {
                    Some(Some(root)) => self.inside("data_root", Path::new(root)),
                    Some(None) => Err("cosmos.toml の data_root が文字列でない".into()),
                    None => Ok(()),
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("cosmos.toml を読めない: {e}")),
        }
    }

    /// 製品が作ったファイルを読む。リンクに替えられていれば、場所の外を読まないように断る。
    pub fn read_file(&self, path: &Path) -> Result<Vec<u8>, String> {
        let failed = |e: io::Error| format!("ファイルを読めない（{}）: {e}", path.display());
        self.ordinary(path)?;
        fs::read(path).map_err(failed)
    }

    /// この場所の中の、リンクでないファイルか。
    fn ordinary(&self, path: &Path) -> Result<(), String> {
        let kind = path.symlink_metadata();
        let kind = kind.map_err(|e| format!("ファイルを読めない（{}）: {e}", path.display()))?;
        if !kind.is_file() {
            return Err(format!("ふつうのファイルでない: {}", path.display()));
        }
        self.inside("読むファイル", path)
    }

    /// 製品が変更の間に取る鍵（DBの隣の `lock`）を、代わりに取る。返したものを放すまで、製品は変更できない。
    ///
    /// 触れるのは、この場所の中の、製品が作った鍵だけ。DBは開かない。
    pub fn hold(&self, product: &str) -> Result<fs::File, String> {
        let path = self.dir.join("data/cosmos/main").join(match product {
            "wmh" => "underworld/lock",
            "kbp" => "ocean/lock",
            _ => return Err(format!("鍵の場所を知らない製品: {product}")),
        });
        self.ordinary(&path)?;
        let file = fs::File::options().read(true).write(true).open(&path);
        let file = file.map_err(|e| format!("鍵を開けない: {e}"))?;
        let taken = file.try_lock();
        taken.map_err(|e| format!("{product} の鍵を取れない: {e}"))?;
        Ok(file)
    }

    /// 製品が書いたファイル（[`WRITTEN`]）のうち、`words` が残るもの。触れるのは、この場所の中だけ。
    ///
    /// 名前のうち、毎回変わる日時、番号、IDは `*` にする。リンクは、たどらずに断る。
    pub fn holding(&self, words: &str) -> Result<BTreeSet<String>, String> {
        static MOVES: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(-[0-9A-Z]+)+").expect("決まった正規表現"));
        static NUMBER: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"01[0-9A-Z]{24}").expect("決まった正規表現"));
        let words = pieces(words)?;
        let mut found = BTreeSet::new();
        for folder in WRITTEN.iter().filter(|name| self.dir.join(name).exists()) {
            for name in files(&self.dir.join(folder))? {
                let name = format!("{folder}/{name}");
                let mut text = self.read_file(&self.dir.join(&name))?;
                // ACZの控えは、圧縮して置く。
                if name.ends_with(".gz") {
                    text = unpacked(&text).map_err(|e| format!("展開できない（{name}）: {e}"))?;
                }
                if words.is_match(&text) {
                    let name = MOVES.replace_all(&name, "-*");
                    found.insert(NUMBER.replace_all(&name, "*").into_owned());
                }
            }
        }
        Ok(found)
    }

    /// まだないファイルを、場所の中に作る。返すのは、その絶対パス（`/` 区切り）。
    pub fn plant(&self, name: &str, text: &str) -> Result<String, String> {
        let failed = |e: io::Error| format!("ファイルを置けない（{name}）: {e}");
        let path = self.dir.join(name);
        let folder = path.parent().unwrap_or(&self.dir);
        self.inside("置くファイル", &path)?;
        fs::create_dir_all(folder).map_err(failed)?;
        let mut file = fs::File::create_new(&path).map_err(failed)?;
        file.write_all(text.as_bytes()).map_err(failed)?;
        Ok(path.to_string_lossy().replace('\\', "/"))
    }

    /// WMHとKBPが、鍵を待たずに `busy` で断るようにする（それぞれの設定の `lock_wait_seconds`）。
    pub fn no_waiting(&self) -> Result<(), String> {
        const LINE: &str = "lock_wait_seconds = 0\n";
        self.plant("config/wmh.toml", LINE)?;
        let kbp = self.dir.join("config/kbp.toml");
        let text = [&self.read_file(&kbp)?, LINE.as_bytes()].concat();
        fs::write(kbp, text).map_err(|e| format!("KBPの設定を書けない: {e}"))
    }

    /// 製品のDB本体の場所と中身。触れてよいのは、この場所の中の、決まったものだけ。
    fn database(&self, product: &str) -> Result<(PathBuf, Vec<u8>), String> {
        let path = self.dir.join("data/cosmos/main").join(match product {
            "wmh" => "underworld/wmh.sqlite3",
            "kbp" => "ocean/kbp.sqlite3",
            _ => return Err(format!("DBの場所を知らない製品: {product}")),
        });
        // リンクと、場所の外を指すものは、ここで断る。
        let text = self.read_file(&path)?;
        if !text.starts_with(b"SQLite format 3\0") {
            return Err(format!("SQLiteのDBでない: {}", path.display()));
        }
        Ok((path, text))
    }

    /// WMHのDB本体を、読めない中身に替える。
    pub fn break_wmh(&self) -> Result<(), String> {
        let (path, text) = self.database("wmh")?;
        fs::write(&path, vec![0xFF; text.len()]).map_err(|e| format!("DBを壊せない: {e}"))
    }

    /// 製品のデータを、フォルダごと消す。控えも、その中にある。
    pub fn lose(&self, product: &str) -> Result<(), String> {
        let (path, _) = self.database(product)?;
        let failed = |e: io::Error| format!("データを消せない: {e}");
        let folder = path.parent().ok_or("データのフォルダがない")?;
        if !folder.symlink_metadata().map_err(failed)?.is_dir() {
            return Err(format!("ふつうのフォルダでない: {}", folder.display()));
        }
        fs::remove_dir_all(folder).map_err(failed)
    }

    /// リンクをたどった先が、場所の中か。
    fn inside(&self, name: &str, path: &Path) -> Result<(), String> {
        if under(&self.work().join(path), &self.dir)? {
            Ok(())
        } else {
            Err(format!("場所の外を指す: {name}（{}）", path.display()))
        }
    }

    /// 消す。Windowsでは、同じ実行ファイルがほかの場所で動いている間は消せないので、少し待つ。
    pub fn remove(&self) -> Result<(), String> {
        let mut last = Ok(());
        for _ in 0..20 {
            last = fs::remove_dir_all(&self.dir);
            match &last {
                Err(e) if e.kind() != io::ErrorKind::NotFound => {
                    thread::sleep(Duration::from_millis(50));
                }
                _ => return Ok(()),
            }
        }
        last.map_err(|e| format!("場所を消せない（{}）: {e}", self.dir.display()))
    }
}

/// gzipを展開する。
fn unpacked(packed: &[u8]) -> io::Result<Vec<u8>> {
    let mut text = Vec::new();
    MultiGzDecoder::new(packed).read_to_end(&mut text)?;
    Ok(text)
}

/// `words` を3文字ずつに切ったもののどれかに当たる式。一部だけの消し残しも見つける。
pub(crate) fn pieces(words: &str) -> Result<bytes::Regex, String> {
    let letters: Vec<char> = words.chars().collect();
    let parts = letters
        .windows(3)
        .map(|part| regex::escape(&part.iter().collect::<String>()));
    let parts: Vec<String> = parts.collect();
    if parts.is_empty() {
        return Err("探す文字列が短すぎて、関係のない所に当たる".into());
    }
    bytes::Regex::new(&parts.join("|")).map_err(|e| format!("探せない文字列: {e}"))
}

fn executable(product: &str) -> String {
    format!("{product}{}", env::consts::EXE_SUFFIX)
}

/// 写しを書き込むと、並行する起動が「使用中」で失敗することがあるため、まず結ぶ。別のドライブなど、
/// 結べない所では写す。結んだものに書くと元も変わるので、流した後に、元の照合値を見る
/// （[`Settings::unchanged`]）。
pub(crate) fn link(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to.parent().unwrap_or(to))?;
    fs::hard_link(from, to).or_else(|_| fs::copy(from, to).map(drop))
}

/// `path` が `folder` の中か。まだないパスは、今ある親までをたどって見る。
pub(crate) fn under(path: &Path, folder: &Path) -> Result<bool, String> {
    let failed = |e: io::Error| format!("場所を確かめられない（{}）: {e}", path.display());
    let path = absolute(path).map_err(failed)?;
    if path.components().any(|part| part == Component::ParentDir) {
        return Ok(false);
    }
    let existing = path.ancestors().find(|p| p.symlink_metadata().is_ok());
    let existing = existing.unwrap_or(&path).canonicalize().map_err(failed)?;
    Ok(existing.starts_with(folder.canonicalize().map_err(failed)?))
}

/// 場所を、利用者の本物の `cosmos` の中に作らない。
fn not_real_data(places: &Path, parent: impl Fn(&str) -> Option<OsString>) -> Result<(), String> {
    let from = |name: &str, rest: &str| parent(name).map(|value| PathBuf::from(value).join(rest));
    let real = [
        from("LOCALAPPDATA", "cosmos"),
        from("APPDATA", "cosmos"),
        from("XDG_DATA_HOME", "cosmos"),
        from("XDG_CONFIG_HOME", "cosmos"),
        from("HOME", ".local/share/cosmos"),
        from("HOME", ".config/cosmos"),
        from("HOME", "Library/Application Support/cosmos"),
        from("WMH_DATA", ""),
        from("KBP_DATA", ""),
        from("ACZ_DATA", ""),
        from("WMH_CONFIG", ""),
        from("KBP_CONFIG", ""),
        from("ACZ_CONFIG", ""),
    ];
    for real in real.into_iter().flatten().filter(|real| real.exists()) {
        if under(places, &real)? {
            return Err("場所を、利用者のデータのフォルダの中に作ろうとした".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use flate2::{Compression, write::GzEncoder};

    use super::*;

    fn folder(name: &str) -> PathBuf {
        let name = format!("igk-place-{name}-{}", std::process::id());
        let dir = env::temp_dir().join(name);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 中継役の `acz` を置いていない場所では、利用者が入れた `acz` も見つからない。
    #[test]
    fn an_acz_of_the_user_is_hidden_where_it_is_not_used() {
        let place = Place { dir: folder("acz") };
        let (with, without) = (folder("acz-with"), folder("acz-without"));
        fs::write(with.join(format!("acz{}", env::consts::EXE_SUFFIX)), "").unwrap();
        let both = env::join_paths([&with, &without]).unwrap();
        let paths = || {
            let env = place.env_from(|name| (name == "PATH").then(|| both.clone()));
            env::split_paths(&env.unwrap()["PATH"]).collect::<Vec<_>>()
        };
        let relay = place.dir.join("relay");
        assert_eq!(paths(), [relay.clone(), without.clone()]);
        fs::create_dir_all(&relay).unwrap();
        fs::write(place.relay("acz"), "").unwrap();
        assert_eq!(paths(), [relay, with, without]);
        for name in ["acz", "acz-with", "acz-without"] {
            fs::remove_dir_all(folder(name)).unwrap();
        }
    }

    /// 利用者の値は、製品の場所も、鍵も、1つも渡らない。
    #[test]
    fn nothing_of_the_user_reaches_the_products() {
        let place = Place { dir: folder("env") };
        let parent = |name: &str| Some(OsString::from(format!("利用者の{name}")));
        let env = place.env_from(parent).unwrap();
        for (name, value) in &env {
            let value = value.to_string_lossy();
            match name.as_str() {
                "PATH" => {
                    let value = OsString::from(&*value);
                    let paths: Vec<PathBuf> = env::split_paths(&value).collect();
                    assert_eq!(paths, [place.dir.join("relay"), "利用者のPATH".into()]);
                }
                "GIT_CONFIG_NOSYSTEM" => assert_eq!(value, "1"),
                kept if KEPT.contains(&kept) => {}
                _ => assert!(
                    Path::new(&*value).starts_with(&place.dir),
                    "{name}: {value}"
                ),
            }
        }
        for name in ["WMH_ACTOR", "KBP_FOR", "ACZ_TOKEN", "ANTHROPIC_API_KEY"] {
            assert!(!env.contains_key(name), "{name}");
        }
        for name in ["LOCALAPPDATA", "APPDATA", "HOME", "KBP_DATA", "ACZ_CONFIG"] {
            assert!(env.contains_key(name), "{name}");
        }
        fs::remove_dir_all(&place.dir).unwrap();
    }

    /// 一部だけの残りも見つけ、進行役の書いたものと、場所の外は見ない。
    #[test]
    fn only_what_the_products_wrote_is_searched() {
        let place = Place {
            dir: folder("holding"),
        };
        let write = |name: &str, text: &[u8]| {
            let path = place.dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        let words = "琥珀鯨ノ鑰";
        let part = ["\0\u{ff}".as_bytes(), "珀鯨ノ".as_bytes()].concat();
        write("data/a/wmh-20300401-1022-2.sqlite3", &part);
        write("data/a/wmh.sqlite3-wal", words.as_bytes());
        write("data/a/other", "琥珀と鯨".as_bytes());
        write("turn/input.json", words.as_bytes());
        let mut packed = GzEncoder::new(Vec::new(), Compression::default());
        packed.write_all(words.as_bytes()).unwrap();
        let name = "data/a/01ARZ3NDEKTSV4RRFFQ69G5FAV.sqlite3.gz";
        write(name, &packed.finish().unwrap());
        let found = place.holding(words).unwrap();
        let expected = [
            "data/a/*.sqlite3.gz",
            "data/a/wmh-*.sqlite3",
            "data/a/wmh.sqlite3-wal",
        ];
        assert_eq!(found, expected.map(str::to_owned).into());
        assert!(place.holding("琥珀").is_err());
        // 場所の外を指すフォルダは、中を見ずに断る。
        let outside = folder("outside");
        fs::write(outside.join("x"), words).unwrap();
        let link = place.dir.join("work");
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&link, &outside])
            .output();
        if made.is_ok_and(|made| made.status.success()) {
            assert!(place.holding(words).is_err());
            fs::remove_dir(&link).unwrap();
        }
        fs::remove_dir_all(&place.dir).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }

    #[test]
    fn places_are_not_made_inside_the_real_data() {
        let user = folder("user");
        let data = user.join("cosmos/igk");
        fs::create_dir_all(&data).unwrap();
        for name in ["LOCALAPPDATA", "XDG_DATA_HOME", "KBP_DATA", "KBP_CONFIG"] {
            let parent = |asked: &str| (asked == name).then(|| user.clone().into_os_string());
            assert!(not_real_data(&data, parent).is_err(), "{name}");
        }
        assert!(not_real_data(&data, |_| None).is_ok());
        fs::remove_dir_all(&user).unwrap();
    }
}
