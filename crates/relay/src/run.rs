//! 本物を呼び、出力を、終わりを待たずに流しながら取っておく。

use std::ffi::OsString;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// 本物が終わった後、何も来ない出力を待つ上限。本物の出力は終わる前に書き終えているので、
/// ここまで来ないなら、裏に残した子が出力を握っている。
const HELD_OPEN: Duration = Duration::from_secs(1);
/// 本物が終わった後、呼ぶ側の標準入力の終わりを待つ上限。
const STDIN_AFTER_EXIT: Duration = Duration::from_millis(200);

pub struct Done {
    pub exit: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// 読んだ標準入力と、終わりまで読めたか。引き継いだら `None`。
    pub stdin: Option<(Vec<u8>, bool)>,
    /// 呼ぶ側が標準出力を閉じた。`stdout` は、そこまでの分。
    pub stdout_closed: bool,
}

#[derive(Default)]
struct Stream {
    bytes: Vec<u8>,
    /// 本物の出力を読んで待っているなら、待ち始めた時。
    waiting: Option<Instant>,
    ended: bool,
    /// `to` に書けなくなったので、`from` を閉じた。
    closed: bool,
}

type Shared = Arc<Mutex<Stream>>;

fn hold(stream: &Shared) -> std::sync::MutexGuard<'_, Stream> {
    stream.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 本物の標準入力。
pub enum Input {
    /// 中継役のものを、そのまま引き継ぐ。
    Inherit,
    /// 中継役のものを、本物へ流しながら取っておく。
    Stream,
    /// 中継役が用意した中身。
    Given(Vec<u8>),
}

/// `env` は、引き継ぐ環境変数から替える分。`None` は、消す。
pub fn run(
    real: &Path,
    args: &[OsString],
    env: &[(String, Option<String>)],
    input: Input,
    (out, err): (impl Write + Send + 'static, impl Write + Send + 'static),
) -> Result<Done, String> {
    let mut command = Command::new(real);
    for (name, value) in env {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    let mut child = command
        .args(args)
        .stdin(match input {
            Input::Inherit => Stdio::inherit(),
            _ => Stdio::piped(),
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("本物を起動できない: {e}"))?;
    // 本物が読むのをやめても、呼ぶ側が書いた分は、記録のために読み続ける。
    let input = match (input, child.stdin.take()) {
        (Input::Stream, Some(pipe)) => Some(copy(std::io::stdin(), pipe, true)),
        (Input::Given(bytes), Some(mut pipe)) => {
            // 本物が読まずに終わってもよいので、書けたかは見ない。
            thread::spawn(move || pipe.write_all(&bytes));
            None
        }
        _ => None,
    };
    let streams = match (child.stdout.take(), child.stderr.take()) {
        (Some(stdout), Some(stderr)) => [copy(stdout, out, false), copy(stderr, err, false)],
        _ => return Err("本物の出力を受け取れない".into()),
    };

    let status = child
        .wait()
        .map_err(|e| format!("本物の終わりを待てない: {e}"))?;
    let exited = Instant::now();
    let finished = |stream: &Shared| {
        let stream = hold(stream);
        let held = |since: Instant| since.max(exited).elapsed() > HELD_OPEN;
        stream.ended || stream.waiting.is_some_and(held)
    };
    while !streams.iter().all(finished) {
        thread::sleep(Duration::from_millis(2));
    }
    let waiting = |s: &Shared| !hold(s).ended && exited.elapsed() < STDIN_AFTER_EXIT;
    while input.as_ref().is_some_and(waiting) {
        thread::sleep(Duration::from_millis(2));
    }
    let stdin = input.map(|s| {
        let mut s = hold(&s);
        (std::mem::take(&mut s.bytes), s.ended)
    });
    let stdout_closed = hold(&streams[0]).closed;
    let [stdout, stderr] = streams.map(|s| std::mem::take(&mut hold(&s).bytes));
    Ok(Done {
        exit: code(status),
        stdout,
        stderr,
        stdin,
        stdout_closed,
    })
}

/// `from` を読んで `to` に流し、取っておく。`to` に書けなくなったら、`keep_reading` でなければ
/// `from` を閉じる。直接呼んだときと同じように、書く側の書き込みが失敗する。
fn copy(
    mut from: impl Read + Send + 'static,
    to: impl Write + Send + 'static,
    keep_reading: bool,
) -> Shared {
    let shared = Shared::default();
    let stream = shared.clone();
    thread::spawn(move || {
        let mut chunk = vec![0; 64 * 1024];
        let mut to = Some(to);
        loop {
            hold(&stream).waiting = Some(Instant::now());
            let read = from.read(&mut chunk);
            let mut held = hold(&stream);
            held.waiting = None;
            let length = match read {
                Ok(0) => break,
                Ok(length) => length,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            held.bytes.extend_from_slice(&chunk[..length]);
            drop(held);
            let failed = to.as_mut().is_some_and(|to| {
                let written = to.write_all(&chunk[..length]).and_then(|()| to.flush());
                written.is_err()
            });
            if failed {
                to = None;
                if !keep_reading {
                    hold(&stream).closed = true;
                    break;
                }
            }
        }
        // 閉じてから、終わったことにする。
        drop((from, to));
        hold(&stream).ended = true;
    });
    shared
}

fn code(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return 128 + signal;
    }
    status.code().unwrap_or(crate::RELAY_ERROR)
}
