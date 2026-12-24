//! 1回の呼び出しの照合。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::shape::{Issue, Shapes};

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

/// 値を取らないオプション。ほかは、次の引数が値になる。
const FLAGS: [&str; 6] = [
    "--all",
    "--dry-run",
    "--json",
    "--same-version",
    "--secret-checked",
    "--show-restricted",
];

/// オプションでも、その値でもない引数。約束は、オプションとの順を決めていない。
fn placed(args: &[String]) -> impl Iterator<Item = &String> {
    let mut value = false;
    args.iter().filter(move |arg| {
        let is_value = std::mem::take(&mut value);
        let option = !is_value && arg.starts_with("--");
        value = option && !arg.contains('=') && !FLAGS.contains(&arg.as_str());
        !is_value && !option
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
                        for issue in self.shapes.validate(shape, &input, "$") {
                            found.add(Kind::CallerInput, &issue.at, issue.message);
                        }
                    }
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
        for Issue {
            at,
            message,
            reference,
        } in shapes
        {
            let kind = if reference {
                Kind::Reference
            } else {
                Kind::Shape
            };
            found.add(kind, &at, message);
        }
        if ok == Some(true)
            && let Some(op) = op
        {
            self.check_data(exchange.args, &op.op, reply, found);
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
        // IDを読む前の断りは `null`。`--op` を渡していてもよい。
        let refused_early = ok == Some(false) && reply["op"].is_null();
        let given = option(exchange.args, "--op");
        if !refused_early && given.is_some_and(|given| id != Some(given)) {
            found.add(Kind::OpId, "$.op", "--op と違う");
        } else if ok == Some(true) && id.is_none() && op.is_some_and(|o| o.kind == "change") {
            found.add(Kind::OpId, "$.op", "変更が成功したのに、op がない");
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
    }

    /// 形では表せない、操作ごとの決まり。成功の返事に使う。
    fn check_data(&self, args: &[String], op: &str, reply: &Value, found: &mut Found) {
        // 語を変えて件数を見れば中身を探れるので、文での検索と照合は、件数を示さない。
        if ["find", "search", "match"].contains(&op) && !reply["more"]["withheld"].is_null() {
            let message = "文の検索と照合で、withheld が null でない";
            found.add(Kind::Shape, "$.more.withheld", message);
        }
        if op == "version" && reply["data"]["contract"].as_str() != Some(&self.version) {
            let message = format!("束の版 {} と違う", self.version);
            found.add(Kind::Version, "$.data.contract", message);
        }
        if op == "resolve" {
            let given = placed(&args[1..]).count();
            if reply["data"]["items"].as_array().map(Vec::len) != Some(given) {
                let message = "渡した参照の数と違う";
                found.add(Kind::Shape, "$.data.items", message);
            }
        }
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
