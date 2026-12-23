//! 本物の `wmh`、`kbp`、`acz` の前に置く中継役。呼ぶ側への返事は変えずに、やり取りを記録し、
//! 約束の形に合うかを確かめる。実行ファイルの名前で、どの製品になるかが決まる。

mod act;
mod config;
mod contain;
mod faults;
mod mask;
mod record;
mod run;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime};

use contract_check::{Exchange, Kind, Report, Violation, option};
use serde_json::{Value, json};

use faults::{Act, Fired, Reply, When};
use mask::Mask;

/// 中継役の誤りの終了コード。約束の終了コードには含まれない。
const RELAY_ERROR: i32 = 97;
/// 台本で、返事を渡さずに終わるときの終了コード。
const STOPPED: i32 = 98;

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
    // 台本に誤りがあれば、本物を呼ぶ前にここで終わる。
    let fired = faults::claim(&setup, &args)?;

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
    let cwd = env::current_dir().map_err(|e| format!("作業フォルダが分からない: {e}"))?;
    let masked_args: Vec<Value> = raw_args
        .iter()
        .map(|a| mask.text(a.as_encoded_bytes()))
        .collect();
    let mut start = json!({
        "event": "start",
        "product": setup.product,
        "at": now(),
        "args": masked_args,
        "cwd": mask.text(cwd.as_os_str().as_encoded_bytes()),
        "env": mask.product_env(),
        "input": input_record,
    });
    if let Some(fired) = &fired {
        start["fault"] = json!(fired.name);
    }
    let call = record::start(&setup.records, start)?;
    let act = fired.as_ref().map(|f| &f.act);
    let pause = |when| match &fired {
        Some(fired) => wait(&setup.records, fired, call, when, &masked_args),
        None => Ok(()),
    };
    // 中継役の誤り。起きても、終わりの行は残す。
    let mut failed = pause(When::Call).err();

    let ai_files = AiFiles::measure();
    // 返事を、本物の終わりまで手元に置く。
    let holds = matches!(
        act,
        Some(Act::DropReply | Act::Delay(When::Reply, _) | Act::Gate(When::Reply, _))
    );
    let instead = match act {
        Some(Act::Refuse(reply)) => Some(Some(reply)),
        Some(Act::StopBefore) => Some(None),
        _ => None,
    };
    let done = if failed.is_none() && instead.is_none() {
        let out: Box<dyn Write + Send> = if holds {
            Box::new(io::sink())
        } else {
            Box::new(io::stdout())
        };
        Some(run::run(
            &setup.real,
            &raw_args,
            read_stdin,
            (out, io::stderr()),
        )?)
    } else {
        None
    };
    if let Err(message) = contained.release() {
        complain(&message);
    }

    // 本物を呼ばないときも、渡された標準入力は読んで残す。
    let drained = (read_stdin && instead.is_some() && failed.is_none()).then(|| {
        let mut bytes = Vec::new();
        let ended = io::stdin().read_to_end(&mut bytes).is_ok();
        (bytes, ended)
    });
    let stdin = done
        .as_ref()
        .and_then(|d| d.stdin.as_ref())
        .or(drained.as_ref());
    let check = done.as_ref().and_then(|done| {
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
        if let Some(check) = &mut check {
            if unreadable {
                check.violations.push(Violation {
                    kind: Kind::CallerInput,
                    at: "$".into(),
                    message: "--input のファイルを読めない".into(),
                });
            }
            if done.stdout_closed {
                drop_truncated(check, &done.stdout);
            }
        }
        check
    });
    let (ai_added, ai_recreated) = ai_files.added(&mask);
    if done.is_some() && failed.is_none() {
        failed = pause(When::Reply).err();
    }

    // 呼ぶ側に渡すものと、終了コード。
    let mut closed = done.as_ref().is_some_and(|d| d.stdout_closed);
    let (sent, exit) = if failed.is_some() {
        (Reply::none(RELAY_ERROR), RELAY_ERROR)
    } else {
        match (instead, &done) {
            (Some(Some(reply)), _) => {
                let _ = io::stderr().write_all(&reply.stderr);
                closed = !deliver(&reply.stdout);
                (reply.clone(), reply.exit)
            }
            (None, Some(done)) if !matches!(act, Some(Act::DropReply)) => {
                if holds {
                    closed = !deliver(&done.stdout);
                }
                let sent = Reply {
                    stdout: done.stdout.clone(),
                    stderr: done.stderr.clone(),
                    exit: done.exit,
                };
                (sent, done.exit)
            }
            (_, done) => {
                let mut sent = Reply::none(STOPPED);
                sent.stderr = done.as_ref().map_or_else(Vec::new, |d| d.stderr.clone());
                (sent, STOPPED)
            }
        }
    };

    let mut end = json!({
        "event": "end",
        "call": call,
        "at": now(),
        "exit": done.as_ref().map(|d| d.exit),
        "stdout": done.as_ref().map(|d| mask.text(&d.stdout)),
        "stderr": done.as_ref().map(|d| mask.text(&d.stderr)),
        "stdin": stdin.map(|(bytes, _)| mask.text(bytes)),
        "stdin_ended": stdin.map(|(_, ended)| ended),
        "ai_added": ai_added,
        "ai_recreated": ai_recreated,
        "check": mask.value(json!(check)),
    });
    if closed {
        end["stdout_closed"] = json!(true);
    }
    if let Some(fired) = &fired {
        end["fault"] = json!(fired.name);
        end["sent"] = json!({
            "stdout": mask.text(&sent.stdout),
            "stderr": mask.text(&sent.stderr),
            "exit": sent.exit,
        });
    }
    if let Some(message) = &failed {
        end["error"] = json!(message);
    }
    // 返事は出し終えているので、書けなくても、終了コードは変えない。
    if let Err(message) = record::end(&setup.records, end) {
        complain(&message);
    }
    match failed {
        Some(message) => Err(message),
        None => Ok(exit),
    }
}

/// 台本の行が、この時に待つことを求めていれば、待つ。
fn wait(
    records: &Path,
    fired: &Fired,
    call: u64,
    when: When,
    args: &[Value],
) -> Result<(), String> {
    match fired.act {
        Act::Delay(at, ms) if at == when => {
            thread::sleep(Duration::from_millis(ms));
            Ok(())
        }
        Act::Gate(at, limit) if at == when => {
            let info = json!({
                "name": fired.name,
                "call": call,
                "op": fired.op,
                "when": when,
                "args": args,
            });
            act::gate(records, &format!("{}-{call}", fired.name), &info, limit)
        }
        _ => Ok(()),
    }
}

/// 呼ぶ側に渡せたら `true`。
fn deliver(bytes: &[u8]) -> bool {
    let mut out = io::stdout();
    out.write_all(bytes).and_then(|()| out.flush()).is_ok()
}

/// 途中で切れた返事から出る違反は、製品の誤りにしない。引数と入力から出るものは残す。
fn drop_truncated(check: &mut Report, stdout: &[u8]) {
    if serde_json::from_slice::<Value>(stdout).is_err() {
        check
            .violations
            .retain(|v| matches!(v.kind, Kind::CallerInput | Kind::UnknownOp));
    }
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
