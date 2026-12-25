//! `git` の門。変えるのは、読む設定の場所だけ。外の送り先は、本物に渡す前に断る。

mod common;

use std::env::{self, consts::EXE_SUFFIX};
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::Duration;

use common::*;
use runner::gate::{self, Hold};

struct Gate {
    folder: Folder,
    real: PathBuf,
}

impl Gate {
    fn new(name: &str) -> Gate {
        let folder = Folder::new(name);
        for name in ["home", "work"] {
            fs::create_dir_all(folder.0.join(name)).unwrap();
        }
        let real = gate::find(&env::var_os("PATH").unwrap()).unwrap();
        gate::install(&folder.0, &launcher(), &real).unwrap();
        Gate { folder, real }
    }

    fn at(&self, name: &str) -> String {
        self.folder
            .0
            .join(name)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// 利用者の設定を読まない形で動かす。門には、ACZと同じように `GIT_*` を渡さない。
    fn run(&self, gated: bool, args: &[&str], given: &[u8]) -> Output {
        let gate = self.folder.0.join(format!("relay/git{EXE_SUFFIX}"));
        let mut command = Command::new(if gated { &gate } else { &self.real });
        for (name, _) in env::vars_os() {
            if name.to_string_lossy().starts_with("GIT_") {
                command.env_remove(name);
            }
        }
        if !gated {
            command.env("GIT_CONFIG_NOSYSTEM", "1");
        }
        command.env("HOME", self.at("home")).args(args);
        command.current_dir(self.at("work")).stdin(Stdio::piped());
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // 読まずに終わる命令には、書けなくてよい。
        let _ = child.stdin.take().unwrap().write_all(given);
        child.wait_with_output().unwrap()
    }

    fn refused(&self) -> usize {
        gate::passed(&self.folder.0).1.len()
    }
}

#[test]
fn arguments_streams_and_exit_codes_pass_through() {
    let gate = Gate::new("gate-same");
    // 1回も通らなければ、閉じ込めたとは言えない。
    let (count, found) = gate::passed(&gate.folder.0);
    assert!(count == 0 && found[0].contains("1回も通っていない"));
    let bytes: Vec<u8> = (0..=255).cycle().take(300_000).collect();
    let odd = [
        "rev-parse",
        "--sq-quote",
        "a b",
        "",
        "\"",
        r"c\",
        r#"d\" e"#,
        "架空",
        "*",
        "%PATH%",
    ];
    let calls: [(&[&str], i32); 6] = [
        (&["init", "--quiet", "--template=", "."], 0),
        (&odd, 0),
        (&["hash-object", "-w", "--stdin"], 0),
        (
            &[
                "cat-file",
                "blob",
                "0123456789012345678901234567890123456789",
            ],
            128,
        ),
        (&["config", "--get", "no.thing"], 1),
        (&["ない命令"], 1),
    ];
    for (args, code) in calls {
        let [plain, gated] = [false, true].map(|gated| gate.run(gated, args, &bytes));
        assert_eq!(plain, gated, "{args:?}");
        assert_eq!(gated.status.code(), Some(code), "{args:?}");
    }
    let blob = gate.run(true, &["hash-object", "--stdin"], &bytes).stdout;
    let blob = String::from_utf8(blob).unwrap();
    assert_eq!(
        gate.run(true, &["cat-file", "blob", blob.trim()], b"")
            .stdout,
        bytes
    );
    assert_eq!(gate::passed(&gate.folder.0), (calls.len() + 2, vec![]));
}

/// `GIT_*` を外されても、場所の外の設定は読まない。
#[test]
fn only_settings_inside_the_place_are_read() {
    let gate = Gate::new("gate-config");
    fs::write(gate.at("home/.gitconfig"), "[igk]\n\tmark = home\n").unwrap();
    let told = gate.run(true, &["config", "--list", "--show-scope"], b"");
    // PC全体の設定（`system`）は、1行も出ない。
    let told = String::from_utf8(told.stdout).unwrap();
    assert_eq!(told.trim(), "global\tigk.mark=home");
}

#[test]
fn only_repositories_inside_the_place_are_reached() {
    let gate = Gate::new("gate-outside");
    let run = |args: &[&str]| gate.run(true, args, b"").status.code();
    let (inside, outside) = (gate.at("remote.git"), gate.at("../gate-outside-other.git"));
    for args in [
        &["init", "--quiet", "--template=", "."] as &[&str],
        &["init", "--quiet", "--bare", "--template=", &inside],
        &["remote", "add", "中", &inside],
        &["remote", "add", "外", "https://example.invalid/x"],
        &["remote", "add", "混ざる", &inside],
        &[
            "remote",
            "set-url",
            "--push",
            "混ざる",
            "ssh://example.invalid/x",
        ],
        &["ls-remote", "中"],
        &["ls-remote", "--quiet", "--", &inside],
        &["ls-remote", "--get-url", "外"],
    ] {
        assert_eq!(run(args), Some(0), "{args:?}");
    }
    assert_eq!(gate.refused(), 0);
    let refused: [&[&str]; 9] = [
        &["push", "外", "main"],
        &["push", "混ざる", "main"],
        &["push"],
        &["-c", "a.b=c", "push", "--", "https://example.invalid/x"],
        &["push", "中", "git::https://example.invalid/x"],
        &["ls-remote", "nobody@example.invalid:x"],
        &["ls-remote", "//example.invalid/x"],
        &["clone", "-b", "main", &outside],
        &["fetch", &outside],
    ];
    for args in refused {
        assert_eq!(run(args), Some(125), "{args:?}");
    }
    assert_eq!(gate.refused(), refused.len());
}

/// 頼んだときの `push` だけが、送る直前と、送った直後で止まる。放せば、そのまま終わる。
#[test]
fn only_a_push_is_held_where_it_was_asked() {
    let gate = Gate::new("gate-hold");
    let dir = &gate.folder.0;
    let run = |args: &[&str]| gate.run(true, args, b"").status.code();
    let remote = gate.at("remote.git");
    assert_eq!(
        run(&["init", "-q", "--bare", "--template=", &remote]),
        Some(0)
    );
    assert_eq!(run(&["init", "-q", "--template=", "."]), Some(0));
    let who = ["-c", "user.name=nobody", "-c", "user.email=nobody"];
    let commit = [&who[..], &["commit", "-q", "--allow-empty", "-m", "架空"]].concat();
    assert_eq!(run(&commit), Some(0));
    let arrived = || gate.run(true, &["ls-remote", &remote], b"").stdout;
    for (at, branch, sent) in [(Hold::Before, "a", false), (Hold::After, "b", true)] {
        let count = arrived().len();
        gate::hold(dir, at).unwrap();
        let to = format!("HEAD:refs/heads/{branch}");
        thread::scope(|scope| {
            let push = scope.spawn(|| run(&["-c", "a.b=c", "push", "-q", &remote, &to]));
            while !gate::held(dir, at) {
                assert!(!push.is_finished());
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(arrived().len() > count, sent);
            gate::release(dir, at).unwrap();
            assert_eq!(push.join().unwrap(), Some(0));
        });
        assert!(arrived().len() > count);
    }
}

/// 門が、門を本物と取り違えて、自分を呼び続けない。
#[test]
fn a_gate_is_never_taken_for_the_real_one() {
    let gate = Gate::new("gate-find");
    let relay = gate.folder.0.join("relay");
    let path = env::var_os("PATH").unwrap();
    let both = env::join_paths([relay.clone()].into_iter().chain(env::split_paths(&path)));
    assert_eq!(gate::find(&both.unwrap()).unwrap(), gate.real);
    assert!(gate.real.is_absolute());
    assert!(gate::find(&OsString::from(Path::new(&relay))).is_err());
}
