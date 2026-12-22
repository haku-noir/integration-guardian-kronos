//! 約束の例を、台本の順に返す代役。実行ファイルの名前で、どの製品になるかが決まる。

mod config;
mod record;

use std::env;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::process::ExitCode;

use serde_json::{Map, Value, json};

use config::{PRODUCTS, Product, Reply, Step};
use record::Record;

/// 代役の誤りの終了コード。約束の終了コードには含まれない。
const STAND_IN_ERROR: u8 = 70;
/// `--op` のない変更の操作を断るときに使う操作ID。
const DEFAULT_OP: &str = "01HZZZZZZZZZZZZZZZZZZZZZZZ";
const HIDDEN: &str = "[伏せた値]";

/// 変更の操作で、返事より先に標準エラーへ出す行。
fn op_line(op: &str) -> String {
    format!("op: {op}")
}

struct Call {
    product: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
    stdin: Option<String>,
}

struct Answer {
    /// 使った段の番号。`always` の返事では `None`。
    step: Option<usize>,
    reply: Value,
    stdout: Value,
    exit: u8,
    /// 標準エラーに出す操作ID。
    op: Option<String>,
}

fn main() -> ExitCode {
    std::panic::set_hook(Box::new(|info| {
        report(&format!("内部の異常: {info}"));
        std::process::exit(STAND_IN_ERROR.into());
    }));
    match run() {
        Ok(exit) => ExitCode::from(exit),
        Err(message) => {
            report(&message);
            ExitCode::from(STAND_IN_ERROR)
        }
    }
}

fn report(message: &str) {
    let line = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let _ = writeln!(io::stderr(), "代役の誤り: {}", hide(&line));
}

fn run() -> Result<u8, String> {
    let exe = env::current_exe().map_err(|e| format!("自分の場所が分からない: {e}"))?;
    let file_name = exe
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let product = file_name.strip_suffix(".exe").unwrap_or(&file_name);
    let known = PRODUCTS.into_iter().find(|p| *p == product);
    let loaded = config::load(&exe.with_file_name("stand-in.toml"), known)?;

    let args: Vec<String> = env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    // 閉じない呼び出し元で止まらないように、`-` があるときだけ、鍵を取る前に読む。
    let stdin = if args.iter().any(|a| a == "-" || a.ends_with("=-")) {
        let mut bytes = Vec::new();
        io::stdin()
            .read_to_end(&mut bytes)
            .map_err(|e| format!("標準入力を読めない: {e}"))?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    } else {
        None
    };
    let call = Call {
        product: product.to_owned(),
        args,
        env: product_env(),
        stdin,
    };

    let record = Record::open(&loaded.log)?;
    let outcome = loaded.config.and_then(|config| {
        let script = config.product(&call.product).ok_or_else(|| {
            format!(
                "実行ファイルの名前が wmh、kbp、acz でない: {}",
                call.product
            )
        })?;
        let answer = choose(script, &call, record.used_steps(&call.product))?;
        append_ai_lines(&call.product, &answer.reply)?;
        Ok(answer)
    });
    record.append(row(&call, &outcome))?;

    let answer = outcome?;
    if let Some(op) = &answer.op {
        writeln!(io::stderr(), "{}", op_line(op))
            .map_err(|e| format!("標準エラーに書けない: {e}"))?;
    }
    writeln!(io::stdout(), "{}", answer.stdout)
        .and_then(|()| io::stdout().flush())
        .map_err(|e| format!("標準出力に書けない: {e}"))?;
    Ok(answer.exit)
}

fn product_env() -> Vec<(String, String)> {
    let mut vars: Vec<(String, String)> = env::vars_os()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .filter(|(k, _)| {
            let upper = k.to_ascii_uppercase();
            PRODUCTS
                .iter()
                .any(|p| upper.starts_with(&format!("{}_", p.to_ascii_uppercase())))
        })
        .collect();
    vars.sort();
    vars
}

/// `--name 値` と `--name=値` の値。
fn option<'a>(args: &'a [String], name: &str) -> Result<Option<&'a str>, String> {
    for (i, arg) in args.iter().enumerate() {
        if arg == name {
            return match args.get(i + 1) {
                Some(value) => Ok(Some(value)),
                None => Err(format!("{name} の値がない")),
            };
        }
        if let Some(value) = arg.strip_prefix(name).and_then(|a| a.strip_prefix('=')) {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

/// 先頭の1語か2語を、操作の名前として読む。
fn operation<'a>(script: &'a Product, args: &[String]) -> Result<(&'a str, bool), String> {
    [2, 1]
        .into_iter()
        .filter(|&n| n <= args.len())
        .find_map(|n| script.ops.get_key_value(&args[..n].join(" ")))
        .map(|(name, &change)| (name.as_str(), change))
        .ok_or_else(|| format!("操作が分からない: {}", args.join(" ")))
}

fn matches(step: &Step, op: &str, args: &[String]) -> bool {
    step.op == op
        && step
            .contains
            .as_ref()
            .is_none_or(|text| args.iter().any(|a| a.contains(text)))
}

fn choose(script: &Product, call: &Call, used: usize) -> Result<Answer, String> {
    let (op, change) = operation(script, &call.args)?;
    if !call.args.iter().any(|a| a == "--json") {
        return Err("--json がない".into());
    }
    let (step, found) = if script.always.iter().any(|s| s.op == op) {
        let found = script.always.iter().find(|s| matches(s, op, &call.args));
        (
            None,
            found.ok_or_else(|| format!("当てはまる返事がない: {op}"))?,
        )
    } else {
        let next = script
            .steps
            .get(used)
            .ok_or_else(|| format!("台本が尽きた: {op}"))?;
        if !matches(next, op, &call.args) {
            let wanted = match &next.contains {
                Some(text) => format!("{}（{text} を含む）", next.op),
                None => next.op.clone(),
            };
            return Err(format!(
                "{}番目の段は {wanted} だが、呼び出しは {}",
                used + 1,
                call.args.join(" ")
            ));
        }
        (Some(used + 1), next)
    };

    let given = if change {
        option(&call.args, "--op")?
    } else {
        None
    };
    let (reply, stdout, exit, op_id) = match &found.reply {
        Reply::Example {
            name,
            exit,
            stdout,
            ai_lines,
        } => {
            let mut stdout = stdout.clone();
            if let Some(id) = given {
                stdout.insert("op".into(), id.into());
            }
            let op_id = change.then(|| {
                stdout
                    .get("op")
                    .and_then(Value::as_str)
                    .unwrap_or(DEFAULT_OP)
                    .to_owned()
            });
            let reply = json!({"example": name, "ai_lines": ai_lines});
            (reply, Value::Object(stdout), *exit, op_id)
        }
        Reply::Failure {
            code,
            exit,
            rule,
            message,
        } => {
            let op_id = change.then(|| given.unwrap_or(DEFAULT_OP).to_owned());
            let message = message
                .clone()
                .unwrap_or_else(|| format!("代役が返す失敗: {code}"));
            let stdout = json!({
                "contract": script.contract,
                "ok": false,
                "space": option(&call.args, "--space")?.unwrap_or("main"),
                "op": op_id,
                "error": {
                    "code": code, "message": message, "rule": rule,
                    "refs": [], "missing": [], "next": [],
                },
            });
            (json!({"fail": code}), stdout, *exit, op_id)
        }
    };
    Ok(Answer {
        step,
        reply,
        stdout,
        exit,
        op: op_id,
    })
}

/// `<製品>_AI` が指す会話の値のファイルに、1回の書き込みで足す。
fn append_ai_lines(product: &str, reply: &Value) -> Result<(), String> {
    let lines = match reply["ai_lines"].as_array() {
        Some(lines) if !lines.is_empty() => lines,
        _ => return Ok(()),
    };
    let key = format!("{}_AI", product.to_ascii_uppercase());
    let Some(value) = env::var_os(&key).filter(|v| !v.is_empty()) else {
        return Ok(());
    };
    let value = value.to_string_lossy();
    let path = value
        .strip_prefix('@')
        .ok_or_else(|| format!("{key} が @<ファイル> の形でない"))?;
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .map_err(|e| format!("会話の値のファイルに書き足せない: {e}"))
}

fn row(call: &Call, outcome: &Result<Answer, String>) -> Map<String, Value> {
    let answer = outcome.as_ref().ok();
    let env: Map<String, Value> = call
        .env
        .iter()
        .map(|(k, v)| {
            let value = if k.eq_ignore_ascii_case("ACZ_TOKEN") {
                HIDDEN.to_owned()
            } else {
                v.clone()
            };
            (k.clone(), value.into())
        })
        .collect();
    let mut row = json!({
        "product": call.product,
        "args": call.args,
        "env": env,
        "stdin": call.stdin,
        "step": answer.and_then(|a| a.step),
        "reply": answer.map(|a| &a.reply),
        "stdout": answer.map(|a| &a.stdout),
        "exit": answer.map_or(STAND_IN_ERROR, |a| a.exit),
        "stand_in_error": outcome.as_ref().err(),
    });
    hide_all(&mut row);
    match row {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// `ACZ_TOKEN` の値が、どこに現れても伏せる。
fn hide(text: &str) -> String {
    env::vars_os()
        .filter(|(k, v)| k.eq_ignore_ascii_case("ACZ_TOKEN") && !v.is_empty())
        .fold(text.to_owned(), |text, (_, token)| {
            text.replace(&*token.to_string_lossy(), HIDDEN)
        })
}

fn hide_all(value: &mut Value) {
    match value {
        Value::String(text) => *text = hide(text),
        Value::Array(items) => items.iter_mut().for_each(hide_all),
        Value::Object(map) => {
            *map = std::mem::take(map)
                .into_iter()
                .map(|(key, mut item)| {
                    hide_all(&mut item);
                    (hide(&key), item)
                })
                .collect();
        }
        _ => {}
    }
}
