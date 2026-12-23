//! 台本の行が、返事や呼び出しの中身を替えること。
//!
//! 替える所が一つでもなければ、何も替えない（空振り）。

use std::env;
use std::ffi::OsString;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{Map, Value};

/// 名前（引数、環境変数）か、JSONの中の場所ごとに、値を替えるか消す。
#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Edit {
    pub set: Map<String, Value>,
    pub remove: Vec<String>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CallEdit {
    pub args: Edit,
    pub env: Edit,
    pub input: Edit,
}

/// 本物に渡すもの。
pub struct Called {
    pub args: Vec<OsString>,
    /// 替えた環境変数。`None` は、消す。
    pub env: Vec<(String, Option<String>)>,
    /// 替えた入力。替えなければ `None`。
    pub input: Option<Vec<u8>>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    Key(String),
    Index(usize),
    All,
}

/// `$.data.items[*].ai` の形の場所。
fn path(text: &str) -> Option<Vec<Step>> {
    let mut rest = text.strip_prefix('$')?;
    let mut steps = Vec::new();
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('.') {
            let end = after.find(['.', '[']).unwrap_or(after.len());
            if end == 0 {
                return None;
            }
            steps.push(Step::Key(after[..end].to_owned()));
            rest = &after[end..];
        } else {
            let (index, after) = rest.strip_prefix('[')?.split_once(']')?;
            steps.push(match index {
                "*" => Step::All,
                number => Step::Index(number.parse().ok()?),
            });
            rest = after;
        }
    }
    (!steps.is_empty()).then_some(steps)
}

/// 同じ場所か、親と子の場所。`[*]` は、どの番号とも重なる。
fn overlaps(a: &[Step], b: &[Step]) -> bool {
    a.iter().zip(b).all(|pair| {
        matches!(
            pair,
            (Step::All, Step::Index(_)) | (Step::Index(_), Step::All)
        ) || pair.0 == pair.1
    })
}

/// `new` が `None` なら消す。場所があれば `true`。`[*]` は、一つでもあれば `true`。
fn apply(value: &mut Value, steps: &[Step], new: Option<&Value>) -> bool {
    let Some((step, rest)) = steps.split_first() else {
        return false;
    };
    if !rest.is_empty() {
        return match step {
            Step::Key(key) => value.get_mut(key).is_some_and(|v| apply(v, rest, new)),
            Step::Index(index) => value.get_mut(index).is_some_and(|v| apply(v, rest, new)),
            Step::All => value.as_array_mut().is_some_and(|items| {
                let each = items.iter_mut();
                each.fold(false, |found, item| apply(item, rest, new) | found)
            }),
        };
    }
    match (step, value) {
        (Step::Key(key), Value::Object(map)) if map.contains_key(key) => {
            match new {
                Some(new) => map.insert(key.clone(), new.clone()),
                None => map.remove(key),
            };
            true
        }
        (Step::Index(index), Value::Array(items)) if *index < items.len() => {
            match new {
                Some(new) => items[*index] = new.clone(),
                None => drop(items.remove(*index)),
            }
            true
        }
        (Step::All, Value::Array(items)) if !items.is_empty() => {
            match new {
                Some(new) => items.fill(new.clone()),
                None => items.clear(),
            }
            true
        }
        _ => false,
    }
}

impl Edit {
    pub fn is_empty(&self) -> bool {
        self.set.is_empty() && self.remove.is_empty()
    }

    /// 台本に書いた場所が、読める形で、順番で結果が変わらないか。
    pub fn check_paths(&self) -> Result<(), String> {
        let mut seen: Vec<(&String, Vec<Step>)> = Vec::new();
        for at in self.set.keys().chain(&self.remove) {
            let steps = path(at).ok_or_else(|| format!("場所の書き方が違う: {at}"))?;
            if let Some((other, _)) = seen.iter().find(|(_, s)| overlaps(s, &steps)) {
                return Err(format!("同じ場所か、親と子の場所がある: {other} と {at}"));
            }
            seen.push((at, steps));
        }
        Ok(())
    }

    /// すべての場所を替えられたら `true`。
    fn json(&self, value: &mut Value) -> bool {
        // 後ろの番号から消すので、番号は、消す前の配列のもの。
        let mut removed: Vec<Option<Vec<Step>>> = self.remove.iter().map(|at| path(at)).collect();
        removed.sort_by(|a, b| b.cmp(a));
        let set = self.set.iter().map(|(at, new)| (path(at), Some(new)));
        for (steps, new) in set.chain(removed.into_iter().map(|steps| (steps, None))) {
            if !steps.is_some_and(|steps| apply(value, &steps, new)) {
                return false;
            }
        }
        true
    }
}

/// JSONの本文を替える。場所がなければ `None`、中身が同じなら `Some(None)`。
/// 替えた本文は、キーの順が変わる。末尾の改行は残す。
fn body(bytes: &[u8], change: impl FnOnce(&mut Value) -> bool) -> Option<Option<Vec<u8>>> {
    let original: Value = serde_json::from_slice(bytes).ok()?;
    let mut value = original.clone();
    if !change(&mut value) {
        return None;
    }
    Some((value != original).then(|| {
        let mut text = value.to_string().into_bytes();
        if bytes.ends_with(b"\n") {
            text.push(b'\n');
        }
        text
    }))
}

/// 替えた返事。空振りなら `None`。
pub fn reply(stdout: &[u8], edit: &Edit) -> Option<Vec<u8>> {
    body(stdout, |value| edit.json(value)).flatten()
}

/// 返事の `contract` と、`version` 操作なら `data.contract` を替える。
pub fn version(stdout: &[u8], version: &str, version_op: bool) -> Option<Vec<u8>> {
    body(stdout, |value| {
        let Some(contract) = value.get_mut("contract") else {
            return false;
        };
        *contract = version.into();
        if version_op && let Some(contract) = value.pointer_mut("/data/contract") {
            *contract = version.into();
        }
        true
    })
    .flatten()
}

/// 替えた入力。場所がなければ `None`、中身が同じなら `Some(None)`。
pub fn input(edit: &Edit, bytes: &[u8]) -> Option<Option<Vec<u8>>> {
    body(bytes, |value| edit.json(value))
}

/// `--name 値` と `--name=値` の場所。値が次の語なら、その長さは2。
fn find(args: &[OsString], name: &str) -> Option<(usize, usize)> {
    args.iter().enumerate().find_map(|(i, arg)| {
        let arg = arg.to_string_lossy();
        if arg == name {
            let next = args.get(i + 1).map(|a| a.to_string_lossy());
            let valued = next.is_some_and(|a| !a.starts_with("--"));
            Some((i, if valued { 2 } else { 1 }))
        } else {
            let rest = arg.strip_prefix(name)?;
            rest.starts_with('=').then_some((i, 1))
        }
    })
}

/// 引数の値を替える。値のある引数がなければ `false`。
pub fn replace_value(args: &mut [OsString], name: &str, value: &str) -> bool {
    match find(args, name) {
        Some((i, 2)) => args[i + 1] = value.into(),
        Some((i, _)) if args[i].to_string_lossy().contains('=') => {
            args[i] = format!("{name}={value}").into();
        }
        _ => return false,
    }
    true
}

/// 引数と環境変数を替える（入力は [`input`]）。消すか替える相手がなければ `None`。
/// `--op` に `"new"` を書くと、`new_op` の値になる。
pub fn call(edit: &CallEdit, args: &[OsString], new_op: &str) -> Option<Called> {
    let mut args = args.to_vec();
    for (name, value) in &edit.args.set {
        let value = match value.as_str()? {
            "new" if name == "--op" => new_op,
            value => value,
        };
        if !replace_value(&mut args, name, value) {
            return None;
        }
    }
    for name in &edit.args.remove {
        let (i, length) = find(&args, name)?;
        args.drain(i..i + length);
    }
    let mut vars = Vec::new();
    for (name, value) in &edit.env.set {
        let value = value.as_str()?;
        if env::var_os(name)? != value {
            vars.push((name.clone(), Some(value.to_owned())));
        }
    }
    for name in &edit.env.remove {
        env::var_os(name)?;
        vars.push((name.clone(), None));
    }
    Some(Called {
        args,
        env: vars,
        input: None,
    })
}

/// 新しい操作ID。時刻、プロセス番号、呼び出しの番号から作るので、重ならない。
pub fn new_op(call: u64) -> String {
    const DIGITS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let millis = now.map_or(0, |d| d.as_millis());
    let value =
        millis << 80 | u128::from(std::process::id()) << 48 | u128::from(call) & 0xffff_ffff_ffff;
    (0..26)
        .rev()
        .map(|i| char::from(DIGITS[(value >> (i * 5)) as usize & 31]))
        .collect()
}
