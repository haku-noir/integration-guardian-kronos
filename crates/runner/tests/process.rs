//! 呼び出し1つ分のプロセスを、孫まで数えて止める。

#![cfg(windows)]

mod common;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use common::*;
use runner::process::Process;

const LIMIT: Duration = Duration::from_secs(60);

fn start(exe: &Path, args: &[&str], data: &Path) -> Process {
    start_with(exe, args, data, None)
}

fn start_with(exe: &Path, args: &[&str], data: &Path, stdin: Option<&str>) -> Process {
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    let mut env: BTreeMap<String, OsString> = BTreeMap::new();
    env.insert("KBP_DATA".into(), data.into());
    env.insert("SystemRoot".into(), std::env::var_os("SystemRoot").unwrap());
    Process::start(&launcher(), exe, &args, &env, data, stdin).unwrap()
}

#[test]
fn the_exit_code_comes_back_and_nothing_is_left() {
    let folder = Folder::new("exit");
    let mut process = start(&small(), &["exit", "7"], &folder.0);
    assert_eq!(process.wait(LIMIT), Ok(Some(7)));
    assert_eq!(process.left(Instant::now() + LIMIT), Ok(vec![]));
    // 起動できないことを、製品の終了コードと取り違えない。
    let mut missing = start(&folder.0.join("missing"), &[], &folder.0);
    assert!(missing.wait(LIMIT).is_err());
}

/// 渡した文字列は、そのまま届いて終わる。渡さなければ、空のまま終わる。
#[test]
fn the_given_text_reaches_the_product() {
    let folder = Folder::new("stdin");
    for (given, length) in [(Some("架空\n"), 7), (Some(""), 0), (None, 0)] {
        let mut process = start_with(&small(), &["stdin"], &folder.0, given);
        assert_eq!(process.wait(LIMIT), Ok(Some(length)), "{given:?}");
    }
    // 読まずに終わっても、止まらない。
    let mut deaf = start_with(&small(), &["exit", "7"], &folder.0, Some("架空"));
    assert_eq!(deaf.wait(LIMIT), Ok(Some(7)));
}

#[test]
fn a_child_left_behind_is_found_and_stopped() {
    let folder = Folder::new("left");
    let ready = folder.0.join("serve.ready");
    let mut server = start(&small(), &["serve"], &folder.0);
    let end = Instant::now() + LIMIT;
    while !ready.exists() {
        assert!(Instant::now() < end, "用意ができない");
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(server.wait(Duration::ZERO), Ok(None));
    // 起動役、製品、その子。
    let left = server.left(Instant::now()).unwrap();
    assert_eq!(left.len(), 3, "{left:?}");
    assert_eq!(
        left.iter().filter(|name| name.starts_with("small")).count(),
        2
    );
    server.kill(LIMIT).unwrap();
    assert_eq!(server.left(Instant::now()), Ok(vec![]));

    // 普通に終わった製品が残した子は、止めずに見つける。
    let mode = folder.0.join("mode.json");
    std::fs::write(&mode, r#"{"leave": "exit"}"#).unwrap();
    let copy = folder.0.join("small.exe");
    std::fs::copy(small(), &copy).unwrap();
    let mut leaves = start(&copy, &["exit", "0"], &folder.0);
    assert_eq!(leaves.wait(LIMIT), Ok(Some(0)));
    let left = leaves
        .left(Instant::now() + Duration::from_millis(200))
        .unwrap();
    assert_eq!(left.len(), 1, "{left:?}");
}

/// 出力は、受け取ると言ったときだけ、終わりまで全部が残る。
#[test]
fn the_output_is_heard_only_when_asked() {
    let folder = Folder::new("heard");
    std::fs::write(folder.0.join("mode.json"), r#"{"contract": "架空の版"}"#).unwrap();
    let copy = folder.0.join("small.exe");
    std::fs::copy(small(), &copy).unwrap();
    let mut env: BTreeMap<String, OsString> = BTreeMap::new();
    env.insert("KBP_DATA".into(), folder.0.clone().into());
    env.insert("SystemRoot".into(), std::env::var_os("SystemRoot").unwrap());
    let args = ["version".to_owned()];
    let mut heard = Process::listen(&launcher(), &copy, &args, &env, &folder.0).unwrap();
    let (exit, text) = heard.finish(LIMIT).unwrap();
    assert!(exit == 0 && text[0].contains("架空の版"), "{text:?}");
    let mut quiet = start(&copy, &["version"], &folder.0);
    assert_eq!(quiet.finish(LIMIT), Ok((0, vec![])));
}

/// 1つだけを強制終了すると、一緒に止まらなかった子が、残ったものとして見つかる。
#[test]
fn killing_only_the_server_shows_what_stays() {
    let folder = Folder::new("only");
    let until = |process: &mut Process, count| {
        let end = Instant::now() + LIMIT;
        while process.left(Instant::now()).unwrap().len() < count {
            assert!(Instant::now() < end, "起動しない");
            thread::sleep(Duration::from_millis(5));
        }
    };
    let listen = |op: &str| {
        let mut env: BTreeMap<String, OsString> = BTreeMap::new();
        env.insert("KBP_DATA".into(), folder.0.clone().into());
        env.insert("SystemRoot".into(), std::env::var_os("SystemRoot").unwrap());
        let args = [op.to_owned()];
        Process::listen(&launcher(), &small(), &args, &env, &folder.0).unwrap()
    };
    let mut alone = listen("sleep");
    until(&mut alone, 2);
    assert_eq!(alone.kill_only(LIMIT), Ok(vec![]));
    // もう終わったものは、「途中で止めた」ことにならない。
    assert!(alone.kill_only(LIMIT).unwrap_err().contains("終わっていた"));

    let mut leaves = listen("serve");
    until(&mut leaves, 3);
    // 起動役とサーバーが終わり、子だけが残る。名前は、混んだPCで調べられないことがあるので、数で見る。
    let left = leaves.kill_only(Duration::from_secs(2)).unwrap();
    assert_eq!(left.len(), 1, "{left:?}");
}
