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

pub struct Done {
    pub exit: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Default)]
struct Stream {
    bytes: Vec<u8>,
    /// 本物の出力を読んで待っているなら、待ち始めた時。
    waiting: Option<Instant>,
    ended: bool,
}

type Shared = Arc<Mutex<Stream>>;

fn hold(stream: &Shared) -> std::sync::MutexGuard<'_, Stream> {
    stream.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `stdin` が `None` なら、中継役の標準入力をそのまま引き継ぐ。
pub fn run(
    real: &Path,
    args: &[OsString],
    stdin: Option<Vec<u8>>,
    (out, err): (impl Write + Send + 'static, impl Write + Send + 'static),
) -> Result<Done, String> {
    let mut child = Command::new(real)
        .args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::inherit()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("本物を起動できない: {e}"))?;
    if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
        // 本物が読まずに終わることもあるので、書けなくてもよい。
        thread::spawn(move || pipe.write_all(&bytes));
    }
    let streams = match (child.stdout.take(), child.stderr.take()) {
        (Some(stdout), Some(stderr)) => [forward(stdout, out), forward(stderr, err)],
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
    let [stdout, stderr] = streams.map(|s| std::mem::take(&mut hold(&s).bytes));
    Ok(Done {
        exit: code(status),
        stdout,
        stderr,
    })
}

fn forward(mut from: impl Read + Send + 'static, mut to: impl Write + Send + 'static) -> Shared {
    let shared = Shared::default();
    let stream = shared.clone();
    thread::spawn(move || {
        let mut chunk = vec![0; 64 * 1024];
        let mut open = true;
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
            // 呼ぶ側が読むのをやめても、記録のために、本物の出力は読み切る。
            open = open
                && to
                    .write_all(&chunk[..length])
                    .and_then(|()| to.flush())
                    .is_ok();
        }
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
