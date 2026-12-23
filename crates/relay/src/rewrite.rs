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

    /// 台本に書いた場所が、読める形か。
    pub fn check_paths(&self) -> Result<(), String> {
        let mut paths = self.set.keys().chain(&self.remove);
        match paths.find(|p| path(p).is_none()) {
            Some(bad) => Err(format!("場所の書き方が違う: {bad}")),
            None => Ok(()),
        }
    }

    /// すべての場所を替えられたら `true`。
    fn json(&self, value: &mut Value) -> bool {
        let set = self.set.iter().map(|(at, new)| (at, Some(new)));
        let changes = set.chain(self.remove.iter().map(|at| (at, None)));
        for (at, new) in changes {
            if !path(at).is_some_and(|steps| apply(value, &steps, new)) {
                return false;
            }
        }
        true
    }
}

/// JSONの本文を替える。キーの順は変わる。末尾の改行は残す。
fn body(bytes: &[u8], change: impl FnOnce(&mut Value) -> bool) -> Option<Vec<u8>> {
    let mut value: Value = serde_json::from_slice(bytes).ok()?;
    if !change(&mut value) {
        return None;
    }
    let mut text = value.to_string().into_bytes();
    if bytes.ends_with(b"\n") {
        text.push(b'\n');
    }
    Some(text)
}

pub fn reply(stdout: &[u8], edit: &Edit) -> Option<Vec<u8>> {
    body(stdout, |value| edit.json(value))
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

/// `input` は、呼ぶ側の入力。`--op` に `"new"` を書くと、`new_op` の値になる。
pub fn call(
    edit: &CallEdit,
    args: &[OsString],
    input: Option<&[u8]>,
    new_op: &str,
) -> Option<Called> {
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
        env::var_os(name)?;
        vars.push((name.clone(), Some(value.as_str()?.to_owned())));
    }
    for name in &edit.env.remove {
        env::var_os(name)?;
        vars.push((name.clone(), None));
    }
    let input = if edit.input.is_empty() {
        None
    } else {
        Some(body(input?, |value| edit.input.json(value))?)
    };
    Some(Called {
        args,
        env: vars,
        input,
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
