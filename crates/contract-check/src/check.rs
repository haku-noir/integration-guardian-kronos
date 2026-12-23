//! 1回の呼び出しの照合。

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::shape::Shapes;

/// 違反の種類。`CallerInput` だけが呼ぶ側の誤りで、ほかは製品の誤り。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// 標準出力が、BOMなしのUTF-8で、JSONが一つだけ、になっていない。
    Output,
    Version,
    /// `ops.json` にない操作。
    UnknownOp,
    Shape,
    ExitCode,
    /// 返事の `op` が、`--op` と違う。
    OpId,
    /// 標準エラーの `op: <ULID>` の行。
    StderrOp,
    /// 返事の `space` が、`--space` と違う（別の領域を読み書きした）。
    Space,
    Reference,
    CallerInput,
}

#[derive(Debug, Serialize)]
pub struct Violation {
    pub kind: Kind,
    /// JSONの中の位置。JSONの外のものは `args`、`stdout`、`stderr`。
    pub at: String,
    /// 短い説明。やり取りの中の値は入れない（記録で伏せる値が、切れて残らないように）。
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub op: Option<String>,
    pub violations: Vec<Violation>,
}

/// 照合する1回のやり取り。
pub struct Exchange<'a> {
    /// 実行ファイルの名前を除いた引数。
    pub args: &'a [String],
    /// `--input` で渡した中身。
    pub input: Option<&'a [u8]>,
    pub stdout: &'a [u8],
    /// 見ていなければ `None`（例には標準エラーがない）。
    pub stderr: Option<&'a [u8]>,
    pub exit: i32,
}

#[derive(Deserialize)]
struct OpsFile {
    exit_codes: BTreeMap<i32, Vec<String>>,
    ops: Vec<Op>,
}

#[derive(Deserialize)]
struct Op {
    op: String,
    #[serde(rename = "type")]
    kind: String,
    input: Option<String>,
    data: String,
}

/// 1製品分の約束。
pub struct Contract {
    version: String,
    ops: BTreeMap<String, Op>,
    exits: BTreeMap<String, i32>,
    shapes: Shapes,
}

/// `--name 値` と `--name=値` の値。
pub fn option<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().enumerate().find_map(|(i, arg)| {
        if arg == name {
            args.get(i + 1).map(String::as_str)
        } else {
            arg.strip_prefix(name)?.strip_prefix('=')
        }
    })
}

impl Contract {
    pub fn new(version: &str, ops: &Value, schema: &Value) -> Result<Contract, String> {
        let file = OpsFile::deserialize(ops).map_err(|e| format!("操作の一覧の形が違う: {e}"))?;
        let shapes = Shapes::compile(schema)?;
        let used = file
            .ops
            .iter()
            .flat_map(|o| [Some(&o.data), o.input.as_ref()]);
        let outer = ["ok".to_owned(), "error".to_owned()];
        if let Some(name) = used.flatten().chain(&outer).find(|n| !shapes.has(n)) {
            return Err(format!("形がない: {name}"));
        }
        let exits = file.exit_codes.into_iter();
        Ok(Contract {
            version: version.to_owned(),
            ops: file.ops.into_iter().map(|o| (o.op.clone(), o)).collect(),
            exits: exits
                .flat_map(|(exit, codes)| codes.into_iter().map(move |c| (c, exit)))
                .collect(),
            shapes,
        })
    }

    /// `--json` のない呼び出しは、照合しない。
    pub fn check(&self, exchange: &Exchange) -> Option<Report> {
        if !exchange.args.iter().any(|a| a == "--json") {
            return None;
        }
        // 先頭の2語か1語を、操作の名前として読む。
        let op = [2, 1]
            .into_iter()
            .filter(|&n| n <= exchange.args.len())
            .find_map(|n| self.ops.get(&exchange.args[..n].join(" ")));
        let mut found = Found(Vec::new());
        if op.is_none() {
            found.add(Kind::UnknownOp, "args", "ops.json にない操作");
        }
        if let Some(reply) = parse_output(exchange.stdout, &mut found) {
            self.check_reply(exchange, op, &reply, &mut found);
        }
        if let Some(input) = exchange.input {
            match serde_json::from_slice::<Value>(input) {
                Ok(input) => {
                    if let Some(shape) = op.and_then(|o| o.input.as_ref()) {
                        for (at, message) in self.shapes.validate(shape, &input, "$") {
                            found.add(Kind::CallerInput, &at, message);
                        }
                    }
                    references(&input, "$", Kind::CallerInput, &mut found);
                }
                Err(_) => found.add(Kind::CallerInput, "$", "入力がJSONでない"),
            }
        }
        Some(Report {
            op: op.map(|o| o.op.clone()),
            violations: found.0,
        })
    }

    fn check_reply(&self, exchange: &Exchange, op: Option<&Op>, reply: &Value, found: &mut Found) {
        if reply["contract"].as_str() != Some(&self.version) {
            let message = format!("束の版 {} と違う", self.version);
            found.add(Kind::Version, "$.contract", message);
        }
        let ok = reply["ok"].as_bool();
        let outer = if ok == Some(false) { "error" } else { "ok" };
        let mut shapes = self.shapes.validate(outer, reply, "$");
        if ok == Some(true)
            && let (Some(op), Some(data)) = (op, reply.get("data"))
        {
            shapes.extend(self.shapes.validate(&op.data, data, "$.data"));
        }
        for (at, message) in shapes {
            found.add(Kind::Shape, &at, message);
        }
        match ok {
            Some(true) if exchange.exit != 0 => {
                found.add(Kind::ExitCode, "$.ok", "成功の返事で、終了コードが0でない");
            }
            Some(false) => {
                let code = reply["error"]["code"].as_str().unwrap_or_default();
                if self.exits.get(code) != Some(&exchange.exit) {
                    let message = "記号と終了コードの対応が違う";
                    found.add(Kind::ExitCode, "$.error.code", message);
                }
            }
            _ => {}
        }
        let id = reply["op"].as_str();
        if option(exchange.args, "--op").is_some_and(|given| id != Some(given)) {
            found.add(Kind::OpId, "$.op", "--op と違う");
        }
        // `null` は、領域が決まる前の断り。
        if let (Some(given), Some(space)) =
            (option(exchange.args, "--space"), reply["space"].as_str())
            && space != given
        {
            found.add(Kind::Space, "$.space", "--space と違う");
        }
        // 返事に操作IDがなければ、IDを読む前に断っているので、行を求めない。
        if let (Some(op), Some(id), Some(stderr)) = (op, id, exchange.stderr)
            && op.kind == "change"
        {
            let text = String::from_utf8_lossy(stderr);
            let lines: Vec<&str> = text
                .lines()
                .filter_map(|l| l.strip_prefix("op: "))
                .collect();
            if lines != [id] {
                let message = "返事の op と同じ `op:` の行が、ちょうど1つではない";
                found.add(Kind::StderrOp, "stderr", message);
            }
        }
        references(reply, "$", Kind::Reference, found);
    }
}

struct Found(Vec<Violation>);

impl Found {
    fn add(&mut self, kind: Kind, at: &str, message: impl Into<String>) {
        self.0.push(Violation {
            kind,
            at: at.to_owned(),
            message: message.into(),
        });
    }
}

fn parse_output(stdout: &[u8], found: &mut Found) -> Option<Value> {
    let body = stdout.strip_prefix(b"\xef\xbb\xbf");
    if body.is_some() {
        found.add(Kind::Output, "stdout", "BOMがある");
    }
    let Ok(text) = std::str::from_utf8(body.unwrap_or(stdout)) else {
        found.add(Kind::Output, "stdout", "UTF-8でない");
        return None;
    };
    let parsed = serde_json::from_str(text).ok();
    if parsed.is_none() {
        found.add(Kind::Output, "stdout", "JSONが一つだけ、になっていない");
    }
    parsed
}

/// 参照の形をした文字列が、約束の書き方かを確かめる。旧版の参照は見ない。
fn references(value: &Value, path: &str, kind: Kind, found: &mut Found) {
    static LIKE: LazyLock<Regex> = LazyLock::new(|| fixed("^(wmh|kbp|acz):[A-Za-z_-]+/"));
    static FULL: LazyLock<Regex> = LazyLock::new(|| {
        fixed("^(wmh|kbp|acz):[a-z]+/[0-9A-HJKMNP-TV-Z]{26}(@[1-9][0-9]*)?(#.+)?$")
    });
    // 今の値だけの種類は、版を持たない（約束2章）。
    static CURRENT: LazyLock<Regex> =
        LazyLock::new(|| fixed("^(wmh:(project|actor|run)|acz:(profile|workspace))/[^#]*@"));
    static GIT: LazyLock<Regex> = LazyLock::new(|| fixed("^git:[^@]+@[0-9a-f]{7,64}(:.+)?$"));
    match value {
        Value::String(text) if !text.contains(char::is_whitespace) => {
            let git = text.starts_with("git:") && !text.starts_with("git://");
            if LIKE.is_match(text) && !FULL.is_match(text) || git && !GIT.is_match(text) {
                found.add(kind, path, "参照の書き方が違う");
            } else if CURRENT.is_match(text) {
                found.add(kind, path, "版のない種類に、版が付いている");
            }
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                references(item, &format!("{path}[{i}]"), kind, found);
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                references(item, &format!("{path}.{key}"), kind, found);
            }
        }
        _ => {}
    }
}

fn fixed(source: &str) -> Regex {
    Regex::new(source).expect("固定の正規表現")
}
