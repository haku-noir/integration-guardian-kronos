//! 本物の `wmh`、`kbp`、`acz` の前に置く中継役。呼ぶ側への返事は変えずに、やり取りを記録し、
//! 約束の形に合うかを確かめる。実行ファイルの名前で、どの製品になるかが決まる。

mod act;
mod config;
mod contain;
mod faults;
mod mask;
mod record;
mod rewrite;
mod run;

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime};

use contract_check::{Contract, Exchange, Kind, Report, Violation, option};
use serde_json::{Value, json};

use faults::{Act, Fired, Reply, When};
use mask::Mask;
use rewrite::Called;
use run::{Done, Input};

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
    let mut mask = Mask::from_env();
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

    // 本物を呼ばないときの、代わりの返事。
    let instead = match act {
        Some(Act::Refuse(reply)) => Some(Some(reply)),
        Some(Act::StopBefore) => Some(None),
        _ => None,
    };
    // 先に読み切った標準入力。本物を呼ばないときと、入力を替えるときだけ読む。
    let needed = match act {
        Some(Act::RewriteCall(edit)) => !edit.input.is_empty(),
        _ => instead.is_some(),
    };
    let drained = (read_stdin && needed && failed.is_none()).then(drain);

    let mut missed = false;
    let mut called = None;
    if let (Some(Act::RewriteCall(edit)), None) = (act, &failed) {
        let source = match &drained {
            Some((bytes, _)) => Some(&bytes[..]),
            None => input.as_deref(),
        };
        called = rewrite::call(edit, &raw_args, source, &rewrite::new_op(call));
        missed = called.is_none();
        // `--input <ファイル>` の中身は、替えたものを記録のフォルダに置いて、指し直す。
        if let (Some(fired), Some(changed), false) = (&fired, &mut called, read_stdin)
            && let Some(bytes) = &changed.input
        {
            let name = format!("{}-{call}.json", fired.name);
            failed = hand_over(&setup.records, &name, bytes, &mut changed.args).err();
        }
    }
    let empty = Vec::new();
    let vars = called.as_ref().map_or(&empty, |c| &c.env);
    for (name, value) in vars {
        if name.eq_ignore_ascii_case("ACZ_TOKEN") {
            mask.add(value.as_deref().unwrap_or_default());
        }
    }

    let ai_files = AiFiles::measure(|key| {
        let changed = vars.iter().find(|(name, _)| name.eq_ignore_ascii_case(key));
        changed.map_or_else(
            || env::var_os(key),
            |(_, value)| value.clone().map(Into::into),
        )
    });
    // 返事を、本物の終わりまで手元に置く。
    let holds = matches!(
        act,
        Some(
            Act::DropReply
                | Act::Delay(When::Reply, _)
                | Act::Gate(When::Reply, _)
                | Act::Version(_)
                | Act::RewriteReply(_)
        )
    );
    let real_args = called.as_ref().map_or(&raw_args, |c| &c.args);
    let done = if failed.is_none() && instead.is_none() {
        let out: Box<dyn Write + Send> = if holds {
            Box::new(io::sink())
        } else {
            Box::new(io::stdout())
        };
        let changed = called.as_ref().and_then(|c| c.input.clone());
        let source = match &drained {
            Some((bytes, _)) => Input::Given(changed.unwrap_or_else(|| bytes.clone())),
            None if read_stdin => Input::Stream,
            None => Input::Inherit,
        };
        let outs = (out, io::stderr());
        Some(run::run(&setup.real, real_args, vars, source, outs)?)
    } else {
        None
    };
    if let Err(message) = contained.release() {
        complain(&message);
    }

    let stdin = done
        .as_ref()
        .and_then(|d| d.stdin.as_ref())
        .or(drained.as_ref());
    // 照合は、本物に渡した引数と入力、本物の返事で行う。
    let check = done.as_ref().and_then(|done| {
        // 終わりまで読めていない入力は、JSONとして読めるときだけ照合する。
        let streamed = stdin.filter(|(bytes, ended)| {
            dash("--input") && (*ended || serde_json::from_slice::<Value>(bytes).is_ok())
        });
        let given = input.as_deref().or(streamed.map(|(bytes, _)| &bytes[..]));
        let mut check = match &called {
            None => exchange(&setup.contract, &args, given, done),
            Some(changed) => {
                let args_of: Vec<String> = changed.args.iter().map(|a| lossy(a)).collect();
                let input_of = changed.input.as_deref().or(given);
                let mut check = exchange(&setup.contract, &args_of, input_of, done);
                // 呼ぶ側の誤りは、台本が替える前のもので見る。
                let callers = exchange(&setup.contract, &args, given, done);
                if let Some(check) = &mut check {
                    let of_caller = |v: &Violation| v.kind == Kind::CallerInput;
                    check.violations.retain(|v| !of_caller(v));
                    let callers = callers.into_iter().flat_map(|c| c.violations);
                    check.violations.extend(callers.filter(of_caller));
                }
                check
            }
        };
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

    // 版か中身を替えた返事。
    let replaced = done.as_ref().and_then(|done| match act {
        Some(Act::Version(value)) => {
            let version_op = fired
                .as_ref()
                .is_some_and(|f| f.op.as_deref() == Some("version"));
            rewrite::version(&done.stdout, value, version_op)
        }
        Some(Act::RewriteReply(edit)) => rewrite::reply(&done.stdout, edit),
        _ => None,
    });
    let edits_reply = matches!(act, Some(Act::Version(_) | Act::RewriteReply(_)));
    missed |= edits_reply && done.is_some() && replaced.is_none();
    if let Some(fired) = fired.as_ref().filter(|_| missed)
        && let Err(message) = faults::missed(&setup, &fired.name)
    {
        complain(&message);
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
                let body = replaced.as_ref().unwrap_or(&done.stdout);
                if holds {
                    closed = !deliver(body);
                }
                let sent = Reply {
                    stdout: body.clone(),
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
    if let Some(changed) = &called {
        end["called"] = difference(&mask, changed, &raw_args);
    }
    if let Some(fired) = &fired {
        end[if missed { "missed" } else { "fault" }] = json!(fired.name);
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

fn lossy(text: &OsStr) -> String {
    text.to_string_lossy().into_owned()
}

/// 標準入力を終わりまで読む。終わりまで読めたかも返す。
fn drain() -> (Vec<u8>, bool) {
    let mut bytes = Vec::new();
    let ended = io::stdin().read_to_end(&mut bytes).is_ok();
    (bytes, ended)
}

/// 替えた入力をファイルにして、`--input` をそこに向ける。
fn hand_over(
    records: &Path,
    name: &str,
    bytes: &[u8],
    args: &mut [OsString],
) -> Result<(), String> {
    let folder = records.join("inputs");
    let path = folder.join(name);
    fs::create_dir_all(&folder)
        .and_then(|()| fs::write(&path, bytes))
        .map_err(|e| format!("替えた入力を書けない: {e}"))?;
    if !rewrite::replace_value(args, "--input", &path.to_string_lossy()) {
        return Err("替えた入力を渡す `--input` がない".into());
    }
    Ok(())
}

fn exchange(
    contract: &Contract,
    args: &[String],
    input: Option<&[u8]>,
    done: &Done,
) -> Option<Report> {
    contract.check(&Exchange {
        args,
        input,
        stdout: &done.stdout,
        stderr: Some(&done.stderr),
        exit: done.exit,
    })
}

/// 本物に渡したもののうち、呼ぶ側が渡したものと違う所。
fn difference(mask: &Mask, called: &Called, raw_args: &[OsString]) -> Value {
    let mut difference = json!({});
    if called.args != raw_args {
        let args = called.args.iter();
        let args: Vec<Value> = args.map(|a| mask.text(a.as_encoded_bytes())).collect();
        difference["args"] = json!(args);
    }
    if !called.env.is_empty() {
        let env = called.env.iter().map(|(name, value)| {
            let value = value.as_ref().map(|v| mask.text(v.as_bytes()));
            (name.clone(), json!(value))
        });
        difference["env"] = Value::Object(env.collect());
    }
    if let Some(input) = &called.input {
        difference["input"] = mask.text(input);
    }
    difference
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
    fn measure(env: impl Fn(&str) -> Option<OsString>) -> AiFiles {
        let mut files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
        for key in ["WMH_AI", "KBP_AI", "ACZ_AI"] {
            let Some(value) = env(key) else {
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
