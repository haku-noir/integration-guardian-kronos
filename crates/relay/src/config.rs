//! 実行ファイルの隣の `relay.json` を読む。環境変数は見ない（途中の製品が渡さないことがある）。

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;

use contract_check::Contract;
use serde::Deserialize;

pub const PRODUCTS: [&str; 3] = ["wmh", "kbp", "acz"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    real: BTreeMap<String, PathBuf>,
    records: PathBuf,
    contracts: PathBuf,
}

pub struct Setup {
    pub product: &'static str,
    pub real: PathBuf,
    pub records: PathBuf,
    pub contract: Contract,
    /// 中継役のフォルダ。`relay.json` と `faults.json` を置く。
    pub base: PathBuf,
    pub contracts: PathBuf,
}

/// 相対パスは、`relay.json` のフォルダから数える。
pub fn load() -> Result<Setup, String> {
    let exe = env::current_exe().map_err(|e| format!("自分の場所が分からない: {e}"))?;
    let name = exe.file_name().unwrap_or_default().to_string_lossy();
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    let product = PRODUCTS
        .into_iter()
        .find(|p| *p == name)
        .ok_or_else(|| format!("実行ファイルの名前が wmh、kbp、acz でない: {name}"))?;

    let base = exe.parent().ok_or("自分の場所が分からない")?;
    let text = fs::read(base.join("relay.json")).map_err(|e| format!("設定を読めない: {e}"))?;
    let file: File = serde_json::from_slice(&text).map_err(|e| format!("設定の形が違う: {e}"))?;
    if let Some(key) = file.real.keys().find(|k| !PRODUCTS.contains(&k.as_str())) {
        return Err(format!("設定の real に、知らない製品がある: {key}"));
    }
    let real = file
        .real
        .get(product)
        .ok_or_else(|| format!("設定に {product} の本物の場所がない"))?;
    let real = base.join(real);
    if !real.is_file() {
        return Err(format!("本物がない: {}", real.display()));
    }
    let same =
        same_file::is_same_file(&real, &exe).map_err(|e| format!("本物を確かめられない: {e}"))?;
    if same {
        return Err("本物の場所が、中継役自身を指している".into());
    }
    let contracts = base.join(file.contracts);
    Ok(Setup {
        product,
        real,
        records: base.join(file.records),
        contract: contract_check::load(&contracts, product)?,
        base: base.to_owned(),
        contracts,
    })
}
