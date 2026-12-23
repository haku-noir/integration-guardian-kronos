//! 台本（`relay.json` の隣の `faults.json`）。呼び出しごとに読み、当てはまる行を一つ選ぶ。
//!
//! 行ごとの回数は、記録のフォルダの `faults-state.json` に置く。記録の鍵を持って書き換えるので、
//! 同時に呼ばれても、同じ回を二度使わない。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;

use contract_check::option;
use serde::de::{Error, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

use crate::config::{PRODUCTS, Setup};
use crate::record;
use crate::rewrite::{CallEdit, Edit};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    faults: Vec<Map<String, Value>>,
}

/// 行のうち、当てはめに使う項目。残りは、起こすこと。
const HEAD: [&str; 6] = ["name", "product", "op", "contains", "nth", "times"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    name: String,
    product: String,
    op: Option<String>,
    contains: Option<String>,
    nth: Option<u64>,
    times: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    /// 本物を呼ぶ前。
    Call,
    /// 本物が終わって、返事を渡す前。
    Reply,
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Delay { when: When, ms: u64 },
    Refuse { code: String, rule: Option<String> },
    StopBefore {},
    DropReply {},
    Gate { when: When, limit_ms: Option<u64> },
    Version { value: String },
    RewriteReply(Edit),
    RewriteCall(Box<CallEdit>),
}

/// 呼び出しに当てはまった行。
pub struct Fired {
    pub name: String,
    /// 呼び出しの操作。`ops.json` にない操作なら `None`。
    pub op: Option<String>,
    pub act: Act,
}

pub enum Act {
    Delay(When, u64),
    Refuse(Reply),
    StopBefore,
    DropReply,
    /// 待つ時と、上限（ミリ秒）。
    Gate(When, u64),
    /// 返事の約束の版。
    Version(String),
    RewriteReply(Edit),
    RewriteCall(Box<CallEdit>),
}

/// 呼ぶ側に渡すもの。
#[derive(Clone)]
pub struct Reply {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub exit: i32,
}

impl Reply {
    /// 何も渡さず、終了コードだけ。
    pub fn none(exit: i32) -> Reply {
        Reply {
            stdout: Vec::new(),
            stderr: Vec::new(),
            exit,
        }
    }
}

#[derive(Deserialize)]
struct Catalog {
    exit_codes: BTreeMap<i32, Vec<String>>,
    ops: Vec<Op>,
}

#[derive(Deserialize)]
struct Op {
    op: String,
    #[serde(rename = "type")]
    kind: String,
}

impl Catalog {
    /// 引数の先頭の2語か1語の操作。
    fn operation(&self, args: &[String]) -> Option<&Op> {
        [2, 1]
            .into_iter()
            .filter(|&n| n <= args.len())
            .find_map(|n| {
                let name = args[..n].join(" ");
                self.ops.iter().find(|o| o.op == name)
            })
    }

    fn exit(&self, code: &str) -> Option<i32> {
        self.exit_codes
            .iter()
            .find_map(|(exit, codes)| codes.iter().any(|c| c == code).then_some(*exit))
    }
}

struct Row {
    head: Head,
    /// 使える回数。`None` は、何回でも。
    times: Option<u64>,
    action: Action,
}

#[derive(Default, Deserialize, Serialize)]
struct Count {
    /// 条件に当てはまった呼び出しの数。
    matched: u64,
    /// 行を選んだ数。空振りでも戻さない。
    used: u64,
    /// 実際に起きた数。
    applied: u64,
    /// 当てはまったが、替える所がなかった数。
    missed: u64,
    /// 使える回数（数か `"all"`）。
    times: Value,
}

/// 台本がなければ `None`。台本に誤りがあれば、どの製品の行でも、`Err`。
pub fn claim(setup: &Setup, args: &[String]) -> Result<Option<Fired>, String> {
    let text = match fs::read(setup.base.join("faults.json")) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("台本を読めない: {e}")),
    };
    let shape = |e| format!("台本の形が違う: {e}");
    serde_json::from_slice::<Unique>(&text).map_err(shape)?;
    let file: File = serde_json::from_slice(&text).map_err(shape)?;
    let catalogs = catalogs(setup)?;
    let mut names = BTreeSet::new();
    let mut rows = Vec::new();
    for (index, map) in file.faults.into_iter().enumerate() {
        let row = row(map, &catalogs).map_err(|e| format!("台本の{}行目: {e}", index + 1))?;
        if !names.insert(row.head.name.clone()) {
            return Err(format!("台本の行の名前が重なる: {}", row.head.name));
        }
        rows.push(row);
    }

    let catalog = &catalogs[setup.product];
    let op = catalog.operation(args);
    let applies = |head: &Head| {
        head.product == setup.product
            && head
                .op
                .as_ref()
                .is_none_or(|name| op.is_some_and(|o| o.op == *name))
            && head
                .contains
                .as_ref()
                .is_none_or(|word| args.iter().any(|a| a.contains(word.as_str())))
    };
    let Some(row) = count(setup, &rows, applies)? else {
        return Ok(None);
    };
    let act = match &row.action {
        Action::Delay { when, ms } => Act::Delay(*when, *ms),
        Action::Refuse { code, rule } => {
            Act::Refuse(refusal(setup, catalog, args, code, rule.as_deref())?)
        }
        Action::StopBefore {} => Act::StopBefore,
        Action::DropReply {} => Act::DropReply,
        Action::Gate { when, limit_ms } => Act::Gate(*when, limit_ms.unwrap_or(60_000)),
        Action::Version { value } => Act::Version(value.clone()),
        Action::RewriteReply(edit) => Act::RewriteReply(edit.clone()),
        Action::RewriteCall(edit) => Act::RewriteCall(edit.clone()),
    };
    Ok(Some(Fired {
        name: row.head.name.clone(),
        op: op.map(|o| o.op.clone()),
        act,
    }))
}

fn catalogs(setup: &Setup) -> Result<BTreeMap<&'static str, Catalog>, String> {
    PRODUCTS
        .into_iter()
        .map(|product| {
            let path = setup.contracts.join(format!("{product}-io/ops.json"));
            let text = fs::read(path).map_err(|e| format!("操作の一覧を読めない: {e}"))?;
            let catalog =
                serde_json::from_slice(&text).map_err(|e| format!("操作の一覧の形が違う: {e}"))?;
            Ok((product, catalog))
        })
        .collect()
}

fn row(map: Map<String, Value>, catalogs: &BTreeMap<&str, Catalog>) -> Result<Row, String> {
    let (head, action): (Map<_, _>, Map<_, _>) = map
        .into_iter()
        .partition(|(key, _)| HEAD.contains(&key.as_str()));
    let head = Head::deserialize(Value::Object(head)).map_err(|e| e.to_string())?;
    let action = Action::deserialize(Value::Object(action)).map_err(|e| e.to_string())?;

    // 名前は、合図のファイルの名前にも使う。
    let banned = |c: char| c.is_control() || "<>:\"/\\|?*".contains(c);
    if head.name.is_empty() || head.name.chars().any(banned) {
        return Err("name が空か、ファイルの名前に使えない字がある".into());
    }
    let product = head.product.as_str();
    let catalog = catalogs
        .get(product)
        .ok_or_else(|| format!("知らない製品: {product}"))?;
    if let Some(op) = &head.op
        && !catalog.ops.iter().any(|o| o.op == *op)
    {
        return Err(format!("{product} にない操作: {op}"));
    }
    if head.nth == Some(0) {
        return Err("nth は1以上".into());
    }
    let times = match &head.times {
        None => Some(1),
        Some(Value::String(all)) if all == "all" => None,
        Some(value) => Some(
            value
                .as_u64()
                .filter(|&n| n > 0)
                .ok_or("times は1以上の数か \"all\"")?,
        ),
    };
    if let Action::Refuse { code, rule } = &action {
        if code == "ok" || catalog.exit(code).is_none() {
            return Err(format!("{product} の約束にない記号: {code}"));
        }
        if code == "blocked" && rule.is_none() {
            return Err("blocked には rule が要る".into());
        }
        let prefix = format!("{}-", product.to_ascii_uppercase());
        let numbered = |rule: &str| {
            rule.strip_prefix(&prefix)
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        };
        // `acz` の rule には、決まった形がない。
        if product != "acz" && rule.as_deref().is_some_and(|r| !numbered(r)) {
            return Err(format!("{product} の rule は {prefix}<番号>"));
        }
    }
    match &action {
        Action::RewriteReply(edit) => {
            if edit.is_empty() {
                return Err("替える所がない".into());
            }
            edit.check_paths()?;
        }
        Action::RewriteCall(edit) => check_call(edit)?,
        _ => {}
    }
    Ok(Row {
        head,
        times,
        action,
    })
}

fn check_call(edit: &CallEdit) -> Result<(), String> {
    let CallEdit { args, env, input } = edit;
    let names = |edit: &Edit| edit.set.keys().chain(&edit.remove).cloned().collect();
    let (args_named, env_named): (Vec<String>, Vec<String>) = (names(args), names(env));
    // 環境変数の名前は、大文字と小文字を区別しない。
    let folded = env_named.iter().map(|n| n.to_ascii_uppercase());
    if repeats(args_named.clone()) || repeats(folded.collect()) {
        return Err("同じ名前が二度ある".into());
    }
    let moves_input = |n: &String| n == "--input" || n == "--match";
    if !input.is_empty() && args_named.iter().any(moves_input) {
        return Err("input を替える行で、--input と --match は変えられない".into());
    }
    if args.is_empty() && env.is_empty() && input.is_empty() {
        return Err("替える所がない".into());
    }
    let mut names = args.set.keys().chain(&args.remove);
    if names.any(|name| !name.starts_with("--") || name.contains('=')) {
        return Err("args には、`--` で始まる名前を書く".into());
    }
    let mut vars = env.set.keys().chain(&env.remove);
    if vars.any(|name| name.is_empty() || name.contains(['=', '\0'])) {
        return Err("env の名前が違う".into());
    }
    let text = |v: &Value| v.as_str().is_some_and(|v| !v.contains('\0'));
    if !args.set.values().chain(env.set.values()).all(text) {
        return Err("args と env の値は文字列".into());
    }
    input.check_paths()
}

fn repeats(mut names: Vec<String>) -> bool {
    names.sort();
    names.windows(2).any(|pair| pair[0] == pair[1])
}

/// 当てはまる行のそれぞれで回数を数え、上から見て、最初に使える行を使う。
fn count<'a>(
    setup: &Setup,
    rows: &'a [Row],
    applies: impl Fn(&Head) -> bool,
) -> Result<Option<&'a Row>, String> {
    update(setup, |state| {
        let mut fired = None;
        for row in rows {
            let count = state.entry(row.head.name.clone()).or_default();
            count.times = row.times.map_or_else(|| json!("all"), Value::from);
            if !applies(&row.head) {
                continue;
            }
            count.matched += 1;
            if fired.is_none()
                && count.matched >= row.head.nth.unwrap_or(1)
                && row.times.is_none_or(|times| count.used < times)
            {
                count.used += 1;
                fired = Some(row);
            }
        }
        fired
    })
}

/// 選んだ行が起きたか（`applied`）、空振りしたか（`missed`）を数える。
pub fn outcome(setup: &Setup, name: &str, applied: bool) -> Result<(), String> {
    update(setup, |state| {
        if let Some(count) = state.get_mut(name) {
            if applied {
                count.applied += 1;
            } else {
                count.missed += 1;
            }
        }
    })
}

/// 記録の鍵を持って、回数の控えを読み、書き換える。
fn update<T>(
    setup: &Setup,
    change: impl FnOnce(&mut BTreeMap<String, Count>) -> T,
) -> Result<T, String> {
    let failed = |e: std::io::Error| format!("台本の回数を書けない: {e}");
    let _lock = record::lock(&setup.records).map_err(failed)?;
    let path = setup.records.join("faults-state.json");
    let mut state: BTreeMap<String, Count> = match fs::read(&path) {
        Ok(text) => serde_json::from_slice(&text)
            .map_err(|e| format!("台本の回数の控え（faults-state.json）が読めない: {e}"))?,
        Err(e) if e.kind() == ErrorKind::NotFound => BTreeMap::new(),
        Err(e) => return Err(failed(e)),
    };
    let result = change(&mut state);
    let next = setup.records.join("faults-state.tmp");
    fs::write(&next, format!("{}\n", json!(state)))
        .and_then(|()| fs::rename(&next, &path))
        .map_err(failed)?;
    Ok(result)
}

/// 約束の形の、断る返事。`--json` がなければ、標準エラーの1行と終了コードだけ。
fn refusal(
    setup: &Setup,
    catalog: &Catalog,
    args: &[String],
    code: &str,
    rule: Option<&str>,
) -> Result<Reply, String> {
    let exit = catalog.exit(code).ok_or("約束にない記号")?;
    let message = "中継役が起こした断り";
    if !args.iter().any(|a| a == "--json") {
        return Ok(Reply {
            stdout: Vec::new(),
            stderr: format!("{message}: {code}\n").into_bytes(),
            exit,
        });
    }
    let bundle = fs::read(setup.contracts.join("bundle.json"))
        .ok()
        .and_then(|text| serde_json::from_slice::<Value>(&text).ok())
        .ok_or("約束の版（bundle.json）を読めない")?;
    // 返事の形を守るため、ULIDでない `--op` は、返事に入れない。
    let ulid = |id: &&str| {
        id.len() == 26
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase() && !b"ILOU".contains(&b))
    };
    let change = catalog.operation(args).is_some_and(|o| o.kind == "change");
    let op = option(args, "--op").filter(|_| change).filter(ulid);
    let reply = json!({
        "contract": bundle["contract"],
        "ok": false,
        "space": option(args, "--space"),
        "op": op,
        "error": {
            "code": code,
            "message": message,
            "rule": rule,
            "refs": [],
            "missing": [],
            "next": [],
        },
    });
    Ok(Reply {
        stdout: format!("{reply}\n").into_bytes(),
        stderr: op
            .map_or_else(String::new, |op| format!("op: {op}\n"))
            .into_bytes(),
        exit,
    })
}

/// 同じ鍵が二度ないかだけを、入れ子の中まで見る。`serde_json` は、後の値で黙って上書きする。
struct Unique;

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Unique, D::Error> {
        deserializer.deserialize_any(Unique)
    }
}

impl<'de> Visitor<'de> for Unique {
    type Value = Unique;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("JSON")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Unique, E> {
        Ok(Unique)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Unique, E> {
        Ok(Unique)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Unique, E> {
        Ok(Unique)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Unique, E> {
        Ok(Unique)
    }

    fn visit_str<E>(self, _: &str) -> Result<Unique, E> {
        Ok(Unique)
    }

    fn visit_unit<E>(self) -> Result<Unique, E> {
        Ok(Unique)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Unique, A::Error> {
        while items.next_element::<Unique>()?.is_some() {}
        Ok(Unique)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Unique, A::Error> {
        let mut keys = BTreeSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !keys.insert(key.clone()) {
                return Err(A::Error::custom(format!("同じ鍵が二度ある: {key}")));
            }
            map.next_value::<Unique>()?;
        }
        Ok(Unique)
    }
}
