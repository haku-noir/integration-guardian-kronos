//! `stand-in.toml` を読み、台本と、そこから使う約束の中身をすべて確かめる。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

pub const PRODUCTS: [&str; 3] = ["wmh", "kbp", "acz"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    contracts: String,
    #[serde(rename = "log")]
    _log: String,
    wmh: Option<RawProduct>,
    kbp: Option<RawProduct>,
    acz: Option<RawProduct>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawProduct {
    #[serde(default)]
    always: Vec<RawStep>,
    #[serde(default)]
    steps: Vec<RawStep>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStep {
    op: String,
    contains: Option<String>,
    example: Option<String>,
    fail: Option<String>,
    rule: Option<String>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct OpsFile {
    contract: String,
    exit_codes: BTreeMap<String, Vec<String>>,
    ops: Vec<OpEntry>,
}

#[derive(Deserialize)]
struct OpEntry {
    op: String,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct ExampleFile {
    op: String,
    exit: u8,
    stdout: serde_json::Map<String, Value>,
    ai_file: Option<AiFile>,
}

#[derive(Deserialize)]
struct AiFile {
    before: Vec<Value>,
    after: Vec<Value>,
}

pub struct Product {
    pub contract: String,
    /// 操作名と、変更の操作か。
    pub ops: BTreeMap<String, bool>,
    pub always: Vec<Step>,
    pub steps: Vec<Step>,
}

pub struct Step {
    pub op: String,
    pub contains: Option<String>,
    pub reply: Reply,
}

pub enum Reply {
    Example {
        name: String,
        exit: u8,
        stdout: serde_json::Map<String, Value>,
        /// 会話の値のファイルに書き足す行。
        ai_lines: Vec<Value>,
    },
    Failure {
        code: String,
        exit: u8,
        rule: Option<String>,
        message: Option<String>,
    },
}

/// 読めた設定。`log` が分かれば、残りが悪くても記録を残せる。
pub struct Loaded {
    pub log: PathBuf,
    pub config: Result<Config, String>,
}

pub struct Config {
    products: BTreeMap<&'static str, Product>,
}

impl Config {
    pub fn product(&self, name: &str) -> Option<&Product> {
        self.products.get(name)
    }
}

/// 相対パスは、設定ファイルのフォルダから数える。
pub fn load(path: &Path, current: Option<&str>) -> Result<Loaded, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("設定を読めない: {e}"))?;
    let table: toml::Table = text.parse().map_err(|e| format!("設定がTOMLでない: {e}"))?;
    let base = path.parent().unwrap_or(Path::new("."));
    let log = table
        .get("log")
        .and_then(toml::Value::as_str)
        .ok_or("設定に記録の置き場所（log）がない")?;
    Ok(Loaded {
        log: base.join(log),
        config: validate(table, base, current),
    })
}

/// 呼ばれていない製品の台本も含めて、すべて確かめる。
fn validate(table: toml::Table, base: &Path, current: Option<&str>) -> Result<Config, String> {
    let raw: RawConfig = table
        .try_into()
        .map_err(|e| format!("設定の形が違う: {e}"))?;
    let contracts = base.join(&raw.contracts);
    let mut products = BTreeMap::new();
    for (name, section) in PRODUCTS.into_iter().zip([raw.wmh, raw.kbp, raw.acz]) {
        if section.is_none() && current != Some(name) {
            continue;
        }
        let product = load_product(&contracts, name, section.unwrap_or_default())?;
        products.insert(name, product);
    }
    Ok(Config { products })
}

fn read_json<T: DeserializeOwned>(path: &Path, what: &str) -> Result<T, String> {
    let bytes = fs::read(path).map_err(|e| format!("{what}を読めない: {e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{what}の形が違う: {e}"))
}

fn load_product(contracts: &Path, name: &str, raw: RawProduct) -> Result<Product, String> {
    let dir = contracts.join(format!("{name}-io"));
    let file: OpsFile = read_json(&dir.join("ops.json"), &format!("{name}の操作の一覧"))?;
    let ops: BTreeMap<String, bool> = file
        .ops
        .into_iter()
        .map(|o| (o.op, o.kind == "change"))
        .collect();
    let mut codes = BTreeMap::new();
    for (exit, names) in file.exit_codes {
        let exit: u8 = exit
            .parse()
            .map_err(|_| format!("{name}の操作の一覧の終了コードが数でない: {exit}"))?;
        if exit != 0 {
            codes.extend(names.into_iter().map(|code| (code, exit)));
        }
    }
    let load_steps = |list: Vec<RawStep>, key: &str| -> Result<Vec<Step>, String> {
        list.into_iter()
            .enumerate()
            .map(|(i, step)| {
                load_step(&dir, &ops, &codes, step)
                    .map_err(|e| format!("{name}.{key} の{}番目: {e}", i + 1))
            })
            .collect()
    };
    let always = load_steps(raw.always, "always")?;
    let steps = load_steps(raw.steps, "steps")?;
    if let Some(step) = steps.iter().find(|s| always.iter().any(|a| a.op == s.op)) {
        return Err(format!(
            "{name}の always と steps の両方に、同じ操作がある: {}",
            step.op
        ));
    }
    Ok(Product {
        contract: file.contract,
        ops,
        always,
        steps,
    })
}

fn load_step(
    dir: &Path,
    ops: &BTreeMap<String, bool>,
    codes: &BTreeMap<String, u8>,
    raw: RawStep,
) -> Result<Step, String> {
    if !ops.contains_key(&raw.op) {
        return Err(format!("操作の一覧にない操作: {}", raw.op));
    }
    let reply = match (raw.example, raw.fail) {
        (Some(name), None) => {
            if raw.rule.is_some() || raw.message.is_some() {
                return Err("rule と message は、fail と一緒にだけ書ける".into());
            }
            load_example(dir, &raw.op, name)?
        }
        (None, Some(code)) => {
            let exit = *codes
                .get(&code)
                .ok_or_else(|| format!("この製品にない失敗の記号: {code}"))?;
            Reply::Failure {
                code,
                exit,
                rule: raw.rule,
                message: raw.message,
            }
        }
        _ => return Err("example と fail の、どちらか一方を書く".into()),
    };
    Ok(Step {
        op: raw.op,
        contains: raw.contains,
        reply,
    })
}

fn load_example(dir: &Path, op: &str, name: String) -> Result<Reply, String> {
    let path = dir.join("examples").join(format!("{name}.json"));
    let example: ExampleFile = read_json(&path, &format!("例 {name} "))?;
    if example.op != op {
        return Err(format!(
            "例 {name} の操作は {} で、段の操作 {op} と違う",
            example.op
        ));
    }
    let ai_lines = match example.ai_file {
        None => Vec::new(),
        Some(AiFile { before, mut after }) => {
            if !after.starts_with(&before) {
                return Err(format!("例 {name} の ai_file が、書き足しの形でない"));
            }
            after.split_off(before.len())
        }
    };
    Ok(Reply::Example {
        name,
        exit: example.exit,
        stdout: example.stdout,
        ai_lines,
    })
}
