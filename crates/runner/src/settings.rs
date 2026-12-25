//! 設定ファイル。どの製品と中継役を使うかと、待つ上限。

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf, absolute};
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::PRODUCTS;
use crate::gate;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    relay: PathBuf,
    contracts: PathBuf,
    places: Option<PathBuf>,
    #[serde(default)]
    limits: Limits,
    wmh: Option<Entry>,
    kbp: Option<Entry>,
    acz: Option<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    exe: PathBuf,
    folder: Option<PathBuf>,
    /// 書き忘れを本物とみなさないように、必ず書かせる。
    stand_in: bool,
    commit: Option<String>,
}

/// 待つ上限（ミリ秒）。
#[derive(Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    call_ms: u64,
    stop_ms: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            call_ms: 60_000,
            stop_ms: 5_000,
        }
    }
}

impl Limits {
    /// 1つの呼び出しの終わりと、用意ができることを待つ。
    pub fn call(&self) -> Duration {
        Duration::from_millis(self.call_ms)
    }

    /// 終わった後に、プロセスがなくなることを待つ。
    pub fn stop(&self) -> Duration {
        Duration::from_millis(self.stop_ms)
    }
}

pub struct Product {
    pub exe: PathBuf,
    /// 実行ファイルと一緒に写すフォルダ。
    pub folder: Option<PathBuf>,
    pub stand_in: bool,
    /// 元のコミットの番号。結果に残すだけで、確かめない。
    pub commit: Option<String>,
    pub exe_sha256: String,
    /// 写すもの全部の照合値。1つのファイルだけなら、`exe_sha256` と同じ。
    pub sha256: String,
}

pub struct Settings {
    /// `launch` を持つ、進行役の実行ファイル。
    pub launcher: PathBuf,
    /// 本物の `git` の絶対パス。
    pub git: PathBuf,
    pub relay: PathBuf,
    pub relay_sha256: String,
    pub contracts: PathBuf,
    /// 場所を作るフォルダ。
    pub places: PathBuf,
    pub limits: Limits,
    pub products: BTreeMap<&'static str, Product>,
}

impl Settings {
    /// 相対パスは、設定ファイルのフォルダから数える。
    pub fn load(path: &Path) -> Result<Settings, String> {
        let text = fs::read_to_string(path).map_err(|e| format!("設定を読めない: {e}"))?;
        let wrong = |what: &str, e| format!("設定の{}行目: {what}", line(&text, &e));
        toml::from_str::<toml::Table>(&text).map_err(|e| wrong("TOMLとして読めない", e))?;
        let file: File = toml::from_str(&text)
            .map_err(|e| wrong("知らない項目か、足りない項目があるか、値の形が違う", e))?;
        let base = absolute(path).map_err(|e| format!("設定の場所が分からない: {e}"))?;
        let from_base = |path: PathBuf| base.with_file_name("").join(path);

        let mut products = BTreeMap::new();
        for (name, entry) in PRODUCTS.into_iter().zip([file.wmh, file.kbp, file.acz]) {
            let Some(Entry {
                exe,
                folder,
                stand_in,
                commit,
            }) = entry
            else {
                continue;
            };
            let folder = folder.map(from_base);
            let exe = match &folder {
                Some(folder) => {
                    let real = |path: &Path| {
                        let failed = |e| format!("{name} の場所を確かめられない: {e}");
                        path.canonicalize().map_err(failed)
                    };
                    let (exe, whole) = (real(&folder.join(exe))?, real(folder)?);
                    let inside = exe.strip_prefix(whole);
                    folder.join(inside.map_err(|_| format!("{name} の exe が、folder の中にない"))?)
                }
                None => from_base(exe),
            };
            // 代役は、隣の `stand-in.toml` がないと動かない。
            if !stand_in && exe.with_file_name("stand-in.toml").exists() {
                return Err(format!("{name} は代役なのに、stand_in が false"));
            }
            let exe_sha256 = file_digest(&exe)?;
            let sha256 = digest(&exe, folder.as_deref())?;
            let product = Product {
                exe,
                folder,
                stand_in,
                commit,
                exe_sha256,
                sha256,
            };
            products.insert(name, product);
        }
        let relay = from_base(file.relay);
        Ok(Settings {
            launcher: env::current_exe().map_err(|e| format!("自分の場所が分からない: {e}"))?,
            git: gate::find(&env::var_os("PATH").unwrap_or_default())?,
            relay_sha256: file_digest(&relay)?,
            relay,
            contracts: from_base(file.contracts),
            places: match file.places {
                Some(places) => from_base(places),
                None => env::temp_dir().join("igk"),
            },
            limits: file.limits,
            products,
        })
    }

    /// 流している間に、製品か中継役が入れ替わっていないか。
    pub fn unchanged(&self) -> Result<(), String> {
        for (name, product) in &self.products {
            if digest(&product.exe, product.folder.as_deref())? != product.sha256 {
                return Err(format!("流している間に、{name} の中身が変わった"));
            }
        }
        if file_digest(&self.relay)? != self.relay_sha256 {
            return Err("流している間に、中継役の中身が変わった".into());
        }
        Ok(())
    }
}

/// 誤りのある行の番号。解析の部品が出す文には、値（鍵のこともある）が入るので、使わない。
pub fn line(text: &str, error: &toml::de::Error) -> usize {
    let start = error.span().map_or(0, |span| span.start);
    text.bytes().take(start).filter(|&b| b == b'\n').count() + 1
}

fn hex(hash: Sha256) -> String {
    let bytes = hash.finalize();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn digest_of(bytes: &[u8]) -> String {
    hex(Sha256::new_with_prefix(bytes))
}

fn file_digest(path: &Path) -> Result<String, String> {
    let failed = |e| format!("照合値を取れない（{}）: {e}", path.display());
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path).map_err(failed)?, &mut hash).map_err(failed)?;
    Ok(hex(hash))
}

/// フォルダなら、名前と照合値の一覧から、1つの照合値を作る。
fn digest(exe: &Path, folder: Option<&Path>) -> Result<String, String> {
    let Some(folder) = folder else {
        return file_digest(exe);
    };
    let mut hash = Sha256::new();
    for name in files(folder)? {
        let sum = file_digest(&folder.join(&name))?;
        hash.update(format!("{name}\0{sum}\n"));
    }
    Ok(hex(hash))
}

/// フォルダの中の全部のファイル。`/` で区切った相対の名前で、名前の順に並べる。
pub fn files(folder: &Path) -> Result<Vec<String>, String> {
    let failed = |e: std::io::Error| format!("フォルダを読めない（{}）: {e}", folder.display());
    let mut found = Vec::new();
    let mut waiting = vec![String::new()];
    while let Some(under) = waiting.pop() {
        for entry in fs::read_dir(folder.join(&under)).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let name = format!("{under}{}", entry.file_name().to_string_lossy());
            let kind = entry.file_type().map_err(failed)?;
            if kind.is_dir() {
                waiting.push(format!("{name}/"));
            } else if kind.is_file() {
                found.push(name);
            } else {
                return Err(format!("製品のフォルダに、リンクがある: {name}"));
            }
        }
    }
    found.sort();
    Ok(found)
}
