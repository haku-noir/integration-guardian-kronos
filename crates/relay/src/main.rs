//! 本物の `wmh`、`kbp`、`acz` の前に置く中継役。呼ぶ側への返事は変えずに、やり取りを記録し、
//! 約束の形に合うかを確かめる。実行ファイルの名前で、どの製品になるかが決まる。

mod config;
mod contain;
mod mask;
mod record;
mod run;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::SystemTime;

use contract_check::{Exchange, Kind, Violation, option};
use serde_json::{Value, json};

use mask::Mask;

/// 中継役の誤りの終了コード。約束の終了コードには含まれない。
const RELAY_ERROR: i32 = 97;

fn main() {
    let exit = relay().unwrap_or_else(|message| {
        complain(&message);
        RELAY_ERROR
    });
    std::process::exit(exit);
}

fn complain(message: &str) {
    let line = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let _ = writeln!(io::stderr(), "中継役の誤り: {line}");
}

fn now() -> String {
    humantime::format_rfc3339_millis(SystemTime::now()).to_string()
}

fn relay() -> Result<i32, String> {
    let setup = config::load()?;
    let raw_args: Vec<OsString> = env::args_os().skip(1).collect();
    let args: Vec<String> = raw_args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let mask = Mask::from_env();

    // `-` が標準入力を指すと分かる引数のときだけ読む。ほかは本物にそのまま渡す。
    let dash = |name| option(&args, name) == Some("-");
    let read_stdin = dash("--input") || dash("--match");
    let mut unreadable = false;
    let (input, input_record) = match option(&args, "--input") {
        Some("-") | None => (None, Value::Null),
        Some(path) => match fs::read(path) {
            Ok(bytes) => {
                let record = mask.text(&bytes);
                (Some(bytes), record)
            }
            Err(e) => {
                unreadable = true;
                (None, json!({"unreadable": e.to_string()}))
            }
        },
    };

    let contained = contain::Contained::new()?;
    let ai_files = AiFiles::measure();
    let cwd = env::current_dir().map_err(|e| format!("作業フォルダが分からない: {e}"))?;
    let call = record::start(
        &setup.records,
        json!({
            "event": "start",
            "product": setup.product,
            "at": now(),
            "args": raw_args.iter().map(|a| mask.text(a.as_encoded_bytes())).collect::<Vec<_>>(),
            "cwd": mask.text(cwd.as_os_str().as_encoded_bytes()),
            "env": mask.product_env(),
            "input": input_record,
        }),
    )?;

    // 失敗を起こす働きを足すときは、呼ぶ前はここ、返事の扱いは `run` に渡す出力先を替える。
    let done = run::run(
        &setup.real,
        &raw_args,
        read_stdin,
        (io::stdout(), io::stderr()),
    )?;
    if let Err(message) = contained.release() {
        complain(&message);
    }

    // 終わりまで読めていない入力は、JSONとして読めるときだけ照合する。
    let streamed = done.stdin.as_ref().filter(|(bytes, ended)| {
        dash("--input") && (*ended || serde_json::from_slice::<Value>(bytes).is_ok())
    });
    let mut check = setup.contract.check(&Exchange {
        args: &args,
        input: input.as_deref().or(streamed.map(|(bytes, _)| &bytes[..])),
        stdout: &done.stdout,
        stderr: Some(&done.stderr),
        exit: done.exit,
    });
    if let Some(check) = check.as_mut().filter(|_| unreadable) {
        check.violations.push(Violation {
            kind: Kind::CallerInput,
            at: "$".into(),
            message: "--input のファイルを読めない".into(),
        });
    }
    let (ai_added, ai_recreated) = ai_files.added(&mask);
    let end = json!({
        "event": "end",
        "call": call,
        "at": now(),
        "exit": done.exit,
        "stdout": mask.text(&done.stdout),
        "stderr": mask.text(&done.stderr),
        "stdin": done.stdin.as_ref().map(|(bytes, _)| mask.text(bytes)),
        "stdin_ended": done.stdin.as_ref().map(|(_, ended)| ended),
        "ai_added": ai_added,
        "ai_recreated": ai_recreated,
        "check": mask.value(json!(check)),
    });
    // 返事は出し終えているので、書けなくても、本物の終了コードを返す。
    if let Err(message) = record::end(&setup.records, end) {
        complain(&message);
    }
    Ok(done.exit)
}

/// 会話の値のファイルと、呼ぶ前の中身。
struct AiFiles(Vec<(PathBuf, Vec<u8>)>);

impl AiFiles {
    fn measure() -> AiFiles {
        let mut files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
        for key in ["WMH_AI", "KBP_AI", "ACZ_AI"] {
            let Some(value) = env::var_os(key) else {
                continue;
            };
            let Some(path) = value.to_string_lossy().strip_prefix('@').map(PathBuf::from) else {
                continue;
            };
            if files.iter().all(|(known, _)| *known != path) {
                let before = fs::read(&path).unwrap_or_default();
                files.push((path, before));
            }
        }
        AiFiles(files)
    }

    /// 呼び出しの間に足された行と、作り直されたか。作り直されていれば、全部の行を返す。
    /// 同時に動くほかの呼び出しが足した行も含む。
    fn added(&self, mask: &Mask) -> (Vec<Value>, bool) {
        let (mut lines, mut recreated) = (Vec::new(), false);
        for (path, before) in &self.0 {
            match fs::read(path) {
                Ok(bytes) => {
                    let new = bytes.strip_prefix(&before[..]).unwrap_or_else(|| {
                        recreated = true;
                        &bytes
                    });
                    let new = new.split(|&b| b == b'\n').filter(|l| !l.is_empty());
                    lines.extend(new.map(|line| mask.text(line)));
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => recreated |= !before.is_empty(),
                Err(e) => lines.push(json!({"unreadable": e.to_string()})),
            }
        }
        (lines, recreated)
    }
}
